using System.Diagnostics;
using System.Windows.Interop;

namespace Winshot;

public sealed record CaptureAnnotationData(BitmapSource RawImage, List<Annotation> Annotations, CaptureEditState? EditState = null);

public interface OverlayWindowControllerDelegate
{
    void OverlayDidCancel(OverlayWindowController controller) { }
    void OverlayDidConfirm(OverlayWindowController controller, BitmapSource? capturedImage, CaptureAnnotationData? annotationData) { }
    void OverlayDidRequestPin(OverlayWindowController controller, BitmapSource image, CaptureAnnotationData? annotationData, PinSource? source) { }
    void OverlayDidRequestOCR(OverlayWindowController controller, OCRScanResult result, BitmapSource? image) { }
    void OverlayDidRequestUpload(OverlayWindowController controller, BitmapSource image, CaptureAnnotationData? annotationData) { }
    void OverlayDidRequestStartRecording(OverlayWindowController controller, Rect rect, ScreenInfo screen) { }
    void OverlayDidRequestStopRecording(OverlayWindowController controller) { }
    void OverlayDidRequestScrollCapture(OverlayWindowController controller, Rect rect, ScreenInfo screen) { }
    void OverlayDidRequestStopScrollCapture(OverlayWindowController controller) { }
    void OverlayDidRequestCopyScrollCapture(OverlayWindowController controller) => OverlayDidRequestStopScrollCapture(controller);
    void OverlayDidRequestCancelScrollCapture(OverlayWindowController controller) { }
    void OverlayDidRequestToggleAutoScroll(OverlayWindowController controller) { }
    void OverlayDidBeginSelection(OverlayWindowController controller) { }
    void OverlayDidChangeSelection(OverlayWindowController controller, Rect globalRect) { }
    void OverlayDidRemoteResizeSelection(OverlayWindowController controller, Rect globalRect) { }
    void OverlayDidFinishRemoteResize(OverlayWindowController controller, Rect globalRect) { }
    BitmapSource? OverlayCrossScreenImage(OverlayWindowController controller) => null;
    BitmapSource? OverlayCrossScreenRawImage(OverlayWindowController controller) => null;
    void OverlayDidChangeSnapMode(OverlayWindowController controller) { }
    void OverlayDidRequestRestoreLastSelection(OverlayWindowController controller) { }
}

public sealed class OverlayWindow : Window
{
    public OverlayWindow(ScreenInfo screen, OverlayView view)
    {
        WindowStyle = WindowStyle.None;
        ResizeMode = ResizeMode.NoResize;
        AllowsTransparency = false;
        WindowStartupLocation = WindowStartupLocation.Manual;
        ShowInTaskbar = false;
        ShowActivated = false;
        Topmost = true;
        Background = Brushes.Black;
        Content = view;
        SourceInitialized += (_, _) =>
        {
            this.MakeToolWindow();
            this.SetCornerPreference(1);
            this.SetClickThrough(true);
            this.SetPixelBounds(screen.PixelBounds);
        };
    }

    /// <summary>
    /// Renders on the GPU while shown, and in software while hidden. WPF keeps a hidden window's GPU back buffer, the
    /// size of the display, and the software renderer draws nothing while the window is hidden, so a hidden overlay
    /// holds no video memory. Switching costs nothing measurable on the next show.
    /// </summary>
    public void RenderOnGpu(bool gpu)
    {
        var handle = new WindowInteropHelper(this).Handle;
        if (handle != IntPtr.Zero && HwndSource.FromHwnd(handle)?.CompositionTarget is { } target)
            target.RenderMode = gpu ? RenderMode.Default : RenderMode.SoftwareOnly;
    }
}

/// <summary>Owns the reusable capture window for one monitor. Public controller geometry is in local DIPs;
/// delegate geometry crossing the monitor boundary is in global physical pixels.</summary>
public sealed class OverlayWindowController : OverlayViewDelegate
{
    private static readonly Dictionary<string, OverlayWindowController> Pool = new(StringComparer.OrdinalIgnoreCase);
    private WeakReference<OverlayWindowControllerDelegate>? delegateReference;
    private int sessionGeneration;
    private bool screenshotInstalled;
    private bool tornDown;
    private bool finishingCapture;
    private long lastShareDismiss;
    private IReadOnlyList<WindowInfo>? windowSnapshot;
    private Rect dismissedSelection;

    public OverlayWindowControllerDelegate? OverlayDelegate
    {
        get => delegateReference != null && delegateReference.TryGetTarget(out var value) ? value : null;
        set => delegateReference = value == null ? null : new(value);
    }

    public ScreenInfo Screen { get; }
    public OverlayView OverlayView { get; }
    public OverlayWindow OverlayWindow { get; }
    public IntPtr WindowNumber => tornDown ? IntPtr.Zero : new WindowInteropHelper(OverlayWindow).Handle;
    public string? CapturedWindowTitle { get; set; }
    public string? CapturedAppName { get; set; }
    public Action<string>? TimingMark { get => OverlayView.TimingMark; set => OverlayView.TimingMark = value; }
    public BitmapSource? ScreenshotImage => OverlayView.ScreenshotImage;
    public Rect SelectionRect => screenshotInstalled ? OverlayView.SelectionRect : dismissedSelection;
    public Rect RemoteSelectionRect => OverlayView.RemoteSelectionRect;
    public bool HasSelection => OverlayView.State != OverlayView.SelectionState.Idle;
    public int? SessionRecordingFPS => OverlayView.SessionRecordingFPS;
    public string? SessionRecordingOnStop => OverlayView.SessionRecordingOnStop;
    public int? SessionRecordingDelay => OverlayView.SessionRecordingDelay;
    public bool? SessionHideRecordingHUD => OverlayView.SessionHideRecordingHUD;
    public Action<BitmapSource, Action<OCRScanResult>> RecognizeTextAndQRCodes { get; set; } = VisionOCR.PerformTextAndQRCodeRecognition;

    public OverlayWindowController(ScreenInfo screen)
    {
        Screen = screen;
        OverlayView = new OverlayView { OverlayDelegate = this, CaptureScreen = screen };
        OverlayWindow = new OverlayWindow(screen, OverlayView);
        // A closed window can't be shown or styled again. WPF closes every window when Winshot quits, before the
        // pooled overlays are torn down, so a closed overlay counts as torn down (and the pool builds a new one).
        OverlayWindow.Closed += (_, _) => tornDown = true;
        OverlayWindow.PreviewKeyDown += (_, e) =>
        {
            if (e.Key == Key.F4 && Keyboard.Modifiers == ModifierKeys.Alt)
            {
                e.Handled = true;
                OverlayViewDidCancel();
            }
        };
        new WindowInteropHelper(OverlayWindow).EnsureHandle();
        WarmPanel();
    }

    public OverlayWindowController(CapturedScreen capture) : this(capture.Screen) => SetScreenshot(capture.Image);

    public static void RebuildOverlayPool(IEnumerable<ScreenInfo>? screens = null)
    {
        var current = (screens ?? ScreenInfo.All).ToDictionary(screen => screen.DeviceName, StringComparer.OrdinalIgnoreCase);
        foreach (var (name, controller) in Pool.ToArray())
        {
            if (current.TryGetValue(name, out var screen) && screen.Equals(controller.Screen)
                && screen.Scale == controller.Screen.Scale && !controller.tornDown)
                continue;
            controller.TearDown();
            Pool.Remove(name);
        }
        foreach (var screen in current.Values)
            _ = PooledController(screen);
    }

    public static OverlayWindowController PooledController(ScreenInfo screen)
    {
        if (Pool.TryGetValue(screen.DeviceName, out var controller))
        {
            if (!controller.tornDown && controller.Screen.Equals(screen) && controller.Screen.Scale == screen.Scale)
                return controller;
            controller.TearDown();
        }
        controller = new OverlayWindowController(screen);
        Pool[screen.DeviceName] = controller;
        return controller;
    }

    public void WarmPanel()
    {
        if (tornDown || OverlayWindow.IsVisible)
            return;
        OverlayWindow.SetClickThrough(true);
        OverlayWindow.SetPixelBounds(Screen.PixelBounds);
        OverlayView.Measure(Screen.DipSize);
        OverlayView.Arrange(Screen.LocalBounds);
        OverlayView.UpdateLayout();
    }

    public void WarmCaptureRendering()
    {
        if (tornDown || screenshotInstalled || OverlayWindow.IsVisible)
            return;
        try
        {
            OverlayView.WarmCaptureRendering();
        }
        finally
        {
            WarmPanel();
        }
    }

    public void SetWindowSnapshot(IReadOnlyList<WindowInfo> candidates)
    {
        windowSnapshot = candidates;
        OverlayView.SetWindowSnapshot(candidates);
    }

    public void SetScreenshot(BitmapSource image)
    {
        if (tornDown)
            return;
        if (!image.IsFrozen)
        {
            image = image.CloneCurrentValue();
            image.Freeze();
        }
        dismissedSelection = default;
        OverlayView.CaptureSourceImage = image;
        OverlayView.ScreenshotImage = image;
        OverlayView.EnsureCustomBeautifyBackgroundLoaded();
        OverlayView.RefreshEffectsPreview();
        screenshotInstalled = true;
    }

    public void ShowOverlay()
    {
        if (!screenshotInstalled || tornDown || OverlayView.IsScrollCapturing)
            return;

        TimingMark?.Invoke("showOverlay begin");
        if (windowSnapshot == null)
            SetWindowSnapshot(WindowList.Snapshot());
        OverlayWindow.SetClickThrough(false);
        if (!OverlayWindow.IsVisible)
        {
            OverlayWindow.RenderOnGpu(true);
            OverlayWindow.Show();
        }
        OverlayWindow.SetPixelBounds(Screen.PixelBounds);
        OverlayView.UpdateLayout();
        OverlayView.RefreshSnapMode();
        TimingMark?.Invoke("showOverlay end");
    }

    public void MakeKey()
    {
        ShowOverlay();
        if (!OverlayWindow.IsVisible)
            return;
        OverlayWindow.MakeKeyAndOrderFront();
        OverlayView.Focus();
        Keyboard.Focus(OverlayView);
    }

    public void ApplySelection(Rect rect) => OverlayView.ApplySelection(rect);
    public void ClearSelection() => OverlayView.ClearSelection();
    public void ApplyFullScreenSelection() => OverlayView.ApplyFullScreenSelection();
    public void RefreshSnapMode() => OverlayView.RefreshSnapMode();
    public void SetAutoRecordMode() => OverlayView.AutoEnterRecordingMode = true;
    public void SetAutoOCRMode() => OverlayView.AutoOCRMode = true;
    public void SetAutoQuickSaveMode() => OverlayView.AutoQuickSaveMode = true;
    public void SetAutoScrollCaptureMode() => OverlayView.AutoScrollCaptureMode = true;
    public void SetAutoConfirmMode() => OverlayView.AutoConfirmMode = true;
    public void SetAutoTranslateOverlayMode(string? targetLang)
    {
        OverlayView.AutoTranslateOverlayMode = true;
        OverlayView.AutoTranslateOverlayLang = targetLang;
    }
    public void ClearAutoTranslateOverlayMode()
    {
        OverlayView.AutoTranslateOverlayMode = false;
        OverlayView.AutoTranslateOverlayLang = null;
    }
    public void EnterRecordingMode()
    {
        OverlayView.IsRecording = true;
        OverlayView.StartMicLevelMonitor();
        OverlayView.UpdateWebcamSetupPreview();
    }
    public void AutoStartRecording() => OverlayViewDidRequestStartRecording(SelectionRect);

    public void SetRemoteSelection(Rect rect, Rect? fullRect = null)
    {
        OverlayView.RemoteSelectionRect = rect.IsEmpty ? default : rect;
        OverlayView.RemoteSelectionFullRect = fullRect is { IsEmpty: false, Width: >= 1 } complete ? complete : rect;
        if (!rect.IsEmpty && rect.Width >= 1 && rect.Height >= 1)
        {
            OverlayView.HoveredSnapRect = null;
            OverlayView.HoveredSnapWindowID = null;
        }
        OverlayView.RefreshSelectionChrome();
    }

    public void SetScrollCaptureState(bool isActive, int stripCount = 0, Size pixelSize = default,
        bool autoScrolling = false, int maxHeight = 30000)
    {
        if (isActive)
        {
            OverlayWindow.SetClickThrough(true);
            HideWindow();
            OverlayView.ScrollCaptureMaxHeight = maxHeight;
            OverlayView.StartScrollCaptureMode();
            UpdateScrollCaptureProgress(stripCount, pixelSize, maxHeight, autoScrolling);
        }
        else
        {
            OverlayView.StopScrollCaptureMode();
            MakeKey();
        }
    }

    public void UpdateScrollCaptureProgress(int stripCount, Size pixelSize, int maxHeight, bool autoScrolling = false)
    {
        OverlayView.ScrollCaptureStripCount = stripCount;
        OverlayView.ScrollCapturePixelSize = pixelSize;
        OverlayView.ScrollCaptureMaxHeight = maxHeight;
        OverlayView.ScrollCaptureAutoScrolling = autoScrolling;
        OverlayView.UpdateScrollCaptureHUD();
    }

    public void UpdateScrollCaptureProgress(int stripCount, Size pixelSize, bool autoScrolling) =>
        UpdateScrollCaptureProgress(stripCount, pixelSize, OverlayView.ScrollCaptureMaxHeight, autoScrolling);

    public void Dismiss()
    {
        if (tornDown)
            return;
        sessionGeneration++;
        if (screenshotInstalled)
            dismissedSelection = OverlayView.SelectionRect;
        screenshotInstalled = false;
        finishingCapture = false;
        OverlayWindow.SetClickThrough(true);
        HideWindow();
        OverlayWindow.Topmost = true;
        OverlayView.Reset();
        windowSnapshot = null;
    }

    /// <summary>Hides the window and lets the GPU memory its capture used go: shortly after, once its last frame is
    /// gone, the hidden overlays render in software (see <see cref="OverlayWindow.RenderOnGpu"/>) and WPF destroys
    /// what they released (see <see cref="VideoMemoryTrim"/>).</summary>
    private void HideWindow()
    {
        bool wasVisible = OverlayWindow.IsVisible;
        OverlayWindow.Hide();
        if (wasVisible)
            VideoMemoryTrim.Schedule(ReleaseHiddenOverlays);
    }

    private static void ReleaseHiddenOverlays()
    {
        foreach (var controller in Pool.Values)
            if (!controller.tornDown && !controller.OverlayWindow.IsVisible)
                controller.OverlayWindow.RenderOnGpu(false);
    }

    public void TearDown()
    {
        if (tornDown)
            return;
        Dismiss();
        tornDown = true;
        OverlayWindow.Close();
    }

    public string? ResolvedAppName()
    {
        if (OverlayView.SelectionIsWindowSnap && OverlayView.SnappedWindowID is { } hwnd && windowSnapshot != null)
        {
            var appName = windowSnapshot.FirstOrDefault(window => window.Handle == hwnd)?.AppName;
            if (!string.IsNullOrEmpty(appName))
                return FilenameFormatter.AppNameForTemplate(appName);
        }
        return SelectionRect.Width >= Screen.DipSize.Width - 1 && SelectionRect.Height >= Screen.DipSize.Height - 1
            ? null : CapturedAppName;
    }

    public BitmapSource? CaptureRegion()
    {
        var stitched = OverlayDelegate?.OverlayCrossScreenRawImage(this);
        return stitched != null ? OverlayView.CompositeSnappedWindow(stitched)
            : OverlayDelegate?.OverlayCrossScreenImage(this) ?? OverlayView.CaptureSelectedRegion();
    }

    public CaptureAnnotationData? CurrentAnnotationDataForHistory()
    {
        var editState = OverlayView.CaptureEditState();
        var selected = OverlayView.Annotations.Where(item => item.IsMovable).ToList();
        if (selected.Count == 0 && !editState.HasEditableState)
            return null;
        var raw = (editState.BeautifyIsWindowSnap ? OverlayView.SnappedWindowImage : null)
            ?? OverlayDelegate?.OverlayCrossScreenRawImage(this) ?? OverlayDelegate?.OverlayCrossScreenImage(this)
            ?? OverlayView.CaptureSelectedRegionRaw();
        if (raw == null)
            return null;
        return new CaptureAnnotationData(raw, ShiftAnnotations(selected, OverlayView.PixelSnappedSelectionRect), editState.HasEditableState ? editState : null);
    }

    private static List<Annotation> ShiftAnnotations(IEnumerable<Annotation> annotations, Rect rect) =>
        annotations.Select(item =>
        {
            var clone = item.Clone();
            clone.Move(-rect.X, -rect.Y);
            return clone;
        }).ToList();

    private void PlayCopySound()
    {
        if (Defaults.Bool("playCopySound", true))
            CaptureSound.Shared.Play();
    }

    private void RememberSelection(Rect rect)
    {
        if (rect.IsEmpty || rect.Width <= 0 || rect.Height <= 0)
            return;
        var global = Screen.LocalToGlobalPixel(rect);
        Defaults.Set("lastSelectionRect", new[] { global.X, global.Y, global.Width, global.Height });
        var frame = Screen.PixelBounds;
        Defaults.Set("lastSelectionScreenFrame", new[] { frame.X, frame.Y, frame.Width, frame.Height });
    }

    public void OverlayViewDidBeginSelection() => OverlayDelegate?.OverlayDidBeginSelection(this);
    public void OverlayViewDidFinishSelection(Rect rect) => OverlayViewSelectionDidChange(rect);
    public void OverlayViewSelectionDidChange(Rect rect) =>
        OverlayDelegate?.OverlayDidChangeSelection(this, rect.IsEmpty || rect.Width == 0 || rect.Height == 0
            ? Rect.Empty : Screen.LocalToGlobalPixel(rect));
    public void OverlayViewDidChangeSnapMode() => OverlayDelegate?.OverlayDidChangeSnapMode(this);
    public void OverlayViewDidRequestRestoreLastSelection() => OverlayDelegate?.OverlayDidRequestRestoreLastSelection(this);
    public void OverlayViewRemoteSelectionDidChange(Rect rect) => OverlayDelegate?.OverlayDidRemoteResizeSelection(this, Screen.LocalToGlobalPixel(rect));
    public void OverlayViewRemoteSelectionDidFinish(Rect rect) => OverlayDelegate?.OverlayDidFinishRemoteResize(this, Screen.LocalToGlobalPixel(rect));

    public void OverlayViewDidCancel()
    {
        Dismiss();
        OverlayDelegate?.OverlayDidCancel(this);
    }

    private enum OutputAction { Copy, ConfirmOnly, QuickSave, FileSave, SaveAs, Pin, Upload, Share, RemoveBackground }

    public void OverlayViewDidConfirm() => _ = OutputAsync(OverlayView.IsAutoConfirmingSelection ? OutputAction.ConfirmOnly : OutputAction.Copy);
    public void OverlayViewDidRequestQuickSave() => _ = OutputAsync(OutputAction.QuickSave);
    public void OverlayViewDidRequestSave()
    {
        if (SaveActionPreference.Current == SaveActionPreference.SaveToFolder)
            OverlayViewDidRequestFileSave();
        else
            OverlayViewDidRequestSaveAs();
    }
    public void OverlayViewDidRequestFileSave() => _ = OutputAsync(OutputAction.FileSave);
    public void OverlayViewDidRequestSaveAs() => _ = OutputAsync(OutputAction.SaveAs);
    public void OverlayViewDidRequestPin() => _ = OutputAsync(OutputAction.Pin);
    public void OverlayViewDidRequestUpload() => _ = OutputAsync(OutputAction.Upload);
    public void OverlayViewDidRequestShare(FrameworkElement? anchorView)
    {
        if (lastShareDismiss == 0 || Stopwatch.GetElapsedTime(lastShareDismiss) >= TimeSpan.FromMilliseconds(500))
            _ = OutputAsync(OutputAction.Share);
    }
    public void OverlayViewDidRequestRemoveBackground() => _ = OutputAsync(OutputAction.RemoveBackground);

    private async Task OutputAsync(OutputAction action)
    {
        if (tornDown || finishingCapture || !screenshotInstalled)
            return;

        int generation = sessionGeneration;
        finishingCapture = true;
        try
        {
            OverlayView.CommitTextFieldIfNeeded();
            var image = CaptureRegion();
            if (image == null)
            {
                OverlayView.ShowOverlayError(L("Could not capture selection"));
                return;
            }

            var data = CurrentAnnotationDataForHistory();
            var rect = OverlayView.PixelSnappedSelectionRect;
            var effects = OverlayView.EffectsConfig;
            var beautify = OverlayView.BeautifyConfig;
            bool useBeautify = OverlayView.BeautifyEnabled;
            var appName = ResolvedAppName();
            var windowTitle = CapturedWindowTitle;
            var originalSize = BitmapUtil.PointSize(image);
            if (useBeautify && OverlayView.SnappedWindowImage is { } snapped)
                image = OverlayView.CompositeSnappedWindow(snapped);
            if (!effects.IsIdentity || useBeautify || action == OutputAction.RemoveBackground)
            {
                var source = image;
                var work = action == OutputAction.RemoveBackground ? OverlayView.BeginWork() : null;
                try
                {
                    image = await Task.Run(async () =>
                    {
                        var edited = !effects.IsIdentity ? ImageEffects.Apply(source, effects) : source;
                        if (useBeautify)
                            edited = BeautifyRenderer.Render(edited, beautify);
                        if (action == OutputAction.RemoveBackground)
                            edited = await BackgroundRemover.RemoveBackgroundAsync(edited);
                        return edited;
                    });
                }
                finally
                {
                    if (work != null)
                        OverlayView.EndWork(work);
                }
            }

            if (generation != sessionGeneration)
                return;
            if (image == null)
            {
                OverlayView.ShowOverlayError(L("Background removal failed. No clear subject was found."));
                return;
            }

            if (action == OutputAction.SaveAs)
            {
                var saved = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
                ImageSaveService.ShowSavePanel(image, windowTitle: windowTitle, appName: appName,
                    sheetWindow: OverlayWindow, completion: success => saved.TrySetResult(success));
                bool success = await saved.Task;
                if (generation == sessionGeneration)
                {
                    if (success)
                        FinishOutput(null, null);
                    else
                        MakeKey();
                }
                return;
            }
            if (action == OutputAction.Share)
            {
                await ShareService.Share(image, WindowNumber);
                if (generation != sessionGeneration)
                    return;
                lastShareDismiss = Stopwatch.GetTimestamp();
                return;
            }

            RememberSelection(rect);
            if (action == OutputAction.Pin)
            {
                var source = new PinSource(Screen.LocalToGlobalPixel(rect),
                    useBeautify ? BeautifyRenderer.ContentRect(originalSize, beautify).Location : null);
                PlayCopySound();
                Dismiss();
                OverlayDelegate?.OverlayDidRequestPin(this, image, data, source);
                return;
            }
            if (action == OutputAction.Upload)
            {
                PlayCopySound();
                Dismiss();
                OverlayDelegate?.OverlayDidRequestUpload(this, image, data);
                return;
            }

            var mode = QuickCaptureMode.Current;
            bool quickOutput = action is OutputAction.QuickSave or OutputAction.RemoveBackground;
            if (action == OutputAction.Copy || quickOutput && mode is QuickCaptureMode.CopyImage or QuickCaptureMode.SaveAndCopyImage)
                ImageEncoder.CopyToClipboard(image);
            FinishOutput(image, action == OutputAction.RemoveBackground ? null : data,
                playSound: action is not (OutputAction.FileSave or OutputAction.ConfirmOnly));
            if (action == OutputAction.FileSave || quickOutput && mode is QuickCaptureMode.SaveToFile or QuickCaptureMode.SaveAndCopyImage or QuickCaptureMode.SaveAndCopyPath)
            {
                ImageSaveService.SaveToConfiguredFolder(image, windowTitle: windowTitle, appName: appName,
                    copyPathToClipboard: quickOutput ? mode == QuickCaptureMode.SaveAndCopyPath ? true : null : null,
                    completion: action == OutputAction.FileSave ? success => { if (success) PlayCopySound(); } : null);
            }
        }
        catch (Exception ex)
        {
            Log.Error("Capture output failed", ex);
            if (generation == sessionGeneration)
            {
                OverlayWindow.Topmost = true;
                OverlayView.ShowOverlayError(L("Failed to save image"));
            }
        }
        finally
        {
            if (generation == sessionGeneration)
                finishingCapture = false;
        }
    }

    private void FinishOutput(BitmapSource? image, CaptureAnnotationData? data, bool playSound = true)
    {
        RememberSelection(OverlayView.PixelSnappedSelectionRect);
        if (playSound)
            PlayCopySound();
        Dismiss();
        OverlayDelegate?.OverlayDidConfirm(this, image, data);
    }

    public void OverlayViewDidRequestOCR()
    {
        if (OverlayView.IsRecognizingText || CaptureRegion() is not { } image)
            return;
        OverlayView.IsRecognizingText = true;
        int generation = sessionGeneration;
        var recognize = RecognizeTextAndQRCodes;
        _ = Task.Run(() =>
        {
            try
            {
                recognize(image, result => OverlayView.Dispatcher.InvokeAsync(() =>
                {
                    if (generation != sessionGeneration || !OverlayView.IsRecognizingText)
                        return;
                    PlayCopySound();
                    Dismiss();
                    OverlayDelegate?.OverlayDidRequestOCR(this, result, image);
                }));
            }
            catch (Exception ex)
            {
                Log.Error("OCR failed", ex);
                OverlayView.Dispatcher.InvokeAsync(() =>
                {
                    if (generation != sessionGeneration)
                        return;
                    OverlayView.IsRecognizingText = false;
                    OverlayView.ShowOverlayError(L("OCR failed"));
                });
            }
        });
    }

    public void OverlayViewDidRequestDetach()
    {
        var view = OverlayView;
        if (!view.ShouldAllowDetach())
            return;
        view.CommitTextFieldIfNeeded();
        var image = OverlayDelegate?.OverlayCrossScreenRawImage(this) ?? OverlayDelegate?.OverlayCrossScreenImage(this)
            ?? view.CaptureSelectedRegionRaw();
        if (image == null)
            return;
        var state = view.SnapshotEditorState();
        var editState = view.CaptureEditState();
        var annotations = ShiftAnnotations(state.Annotations, view.PixelSnappedSelectionRect);
        Dismiss();
        OverlayDelegate?.OverlayDidCancel(this);
        DetachedEditorWindowController.Open(image, state.CurrentTool, state.CurrentColor, state.CurrentStrokeWidth,
            annotations, fromCapture: true, editState: editState.HasEditableState ? editState : null);
    }

    public void OverlayViewDidRequestEnterRecordingMode() => EnterRecordingMode();
    public void OverlayViewDidRequestStartRecording(Rect rect) =>
        OverlayDelegate?.OverlayDidRequestStartRecording(this, Screen.LocalToGlobalPixel(rect), Screen);
    public void OverlayViewDidRequestStopRecording() => OverlayDelegate?.OverlayDidRequestStopRecording(this);
    public WebcamOverlay? DetachWebcamPreview() => OverlayView.DetachWebcamSetupPreview();
    public void OverlayViewDidRequestScrollCapture(Rect rect) =>
        OverlayDelegate?.OverlayDidRequestScrollCapture(this, Screen.LocalToGlobalPixel(rect), Screen);
    public void OverlayViewDidRequestStopScrollCapture() => OverlayDelegate?.OverlayDidRequestStopScrollCapture(this);
    public void OverlayViewDidRequestCopyScrollCapture() => OverlayDelegate?.OverlayDidRequestCopyScrollCapture(this);
    public void OverlayViewDidRequestCancelScrollCapture() => OverlayDelegate?.OverlayDidRequestCancelScrollCapture(this);
    public void OverlayViewDidRequestToggleAutoScroll() => OverlayDelegate?.OverlayDidRequestToggleAutoScroll(this);
}
