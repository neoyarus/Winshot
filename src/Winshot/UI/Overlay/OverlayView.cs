using System.Windows.Controls;

namespace Winshot;

public interface OverlayViewDelegate
{
    void OverlayViewDidFinishSelection(Rect rect) { }
    void OverlayViewSelectionDidChange(Rect rect) { }
    void OverlayViewDidCancel() { }
    void OverlayViewDidConfirm() { }
    void OverlayViewDidRequestSave() { }
    void OverlayViewDidRequestSaveAs() { }
    void OverlayViewDidRequestPin() { }
    void OverlayViewDidRequestOCR() { }
    void OverlayViewDidRequestQuickSave() { }
    void OverlayViewDidRequestFileSave() { }
    void OverlayViewDidRequestUpload() { }
    void OverlayViewDidRequestShare(FrameworkElement? anchorView) { }
    void OverlayViewDidRequestRemoveBackground() { }
    void OverlayViewDidRequestEnterRecordingMode() { }
    void OverlayViewDidRequestStartRecording(Rect rect) { }
    void OverlayViewDidRequestStopRecording() { }
    void OverlayViewDidRequestDetach() { }
    void OverlayViewDidRequestScrollCapture(Rect rect) { }
    void OverlayViewDidRequestStopScrollCapture() { }
    void OverlayViewDidRequestCancelScrollCapture() { }
    void OverlayViewDidRequestCopyScrollCapture() => OverlayViewDidRequestStopScrollCapture();
    void OverlayViewDidRequestToggleAutoScroll() { }
    void OverlayViewDidBeginSelection() { }
    void OverlayViewRemoteSelectionDidChange(Rect rect) { }
    void OverlayViewDidChangeSnapMode() { }
    void OverlayViewRemoteSelectionDidFinish(Rect rect) { }
    void OverlayViewDidRequestAddCapture() { }
    void OverlayViewDidRequestRestoreLastSelection() { }
}

public sealed class OverlayEditorState
{
    public BitmapSource? ScreenshotImage { get; init; }
    public Rect SelectionRect { get; init; }
    public List<Annotation> Annotations { get; init; } = [];
    public List<UndoEntry> UndoStack { get; init; } = [];
    public List<UndoEntry> RedoStack { get; init; } = [];
    public AnnotationTool CurrentTool { get; init; }
    public Color CurrentColor { get; init; }
    public double CurrentStrokeWidth { get; init; }
    public double CurrentMarkerSize { get; init; }
    public double CurrentNumberSize { get; init; }
    public int NumberCounter { get; init; }
    public bool BeautifyEnabled { get; init; }
    public int BeautifyStyleIndex { get; init; }
    public ImageEffectPreset EffectsPreset { get; init; }
    public float EffectsBrightness { get; init; }
    public float EffectsContrast { get; init; }
    public float EffectsSaturation { get; init; }
    public float EffectsSharpness { get; init; }
}

public partial class OverlayView : Canvas, TextEditingCanvas
{
    public enum SelectionState { Idle, Selecting, Selected }

    public OverlayViewDelegate? OverlayDelegate { get; set; }
    public Action<string>? TimingMark { get; set; }
    public virtual bool IsEditorMode => false;
    public virtual bool IsInsideScrollView => false;
    private Panel? chromeParentView;
    public Panel? ChromeParentView
    {
        get => chromeParentView;
        set
        {
            if (ReferenceEquals(chromeParentView, value)) return;
            DetachChrome();
            chromeParentView = value;
            AttachChrome();
        }
    }
    public ScreenInfo? CaptureScreen { get; set; }
    public Rect Bounds => new(RenderSize);
    public virtual Rect CaptureDrawRect => IsEditorMode ? SelectionRect : Bounds;
    public virtual Rect HighlightDimBounds => IsEditorMode ? CaptureDrawRect : SelectionRect;
    public SelectionState State { get; private set; }
    public Rect SelectionRect { get; private set; }
    public bool IsActivelyDrawing => ActiveAnnotation != null;

    private BitmapSource? screenshotImage;
    public BitmapSource? ScreenshotImage
    {
        get => screenshotImage;
        set
        {
            if (ReferenceEquals(value, screenshotImage))
                return;
            if (value is { IsFrozen: false })
            {
                value = value.CloneCurrentValue();
                value.Freeze();
            }
            screenshotImage = value;
            if (CaptureSourceImage != null)
                CaptureSourceImage = value;
            CachedEffectsScreenshot = null;
            cachedSampler = null;
            InvalidateAnnotationCaches();
            ScheduleBoundarySnapIndexBuild();
            if (UsesExternalScreenshotPreview)
                ExternalScreenshotPreviewUpdater?.Invoke(value);
            if (IsEditorMode)
                InvalidateVisual();
            DrawBackground();
            DrawZoomedBackground();
            DrawChrome();
            DrawCommittedAnnotations();
        }
    }

    public BitmapSource? CaptureSourceImage { get; set; }
    public Action<BitmapSource?>? ExternalScreenshotPreviewUpdater { get; set; }
    public bool UsesExternalScreenshotPreview { get; set; }
    public Rect RemoteSelectionRect { get; set; }
    public Rect RemoteSelectionFullRect { get; set; }
    public Action? OnContentChanged { get; set; }

    public OverlayView()
    {
        Focusable = true;
        Background = Brushes.Transparent;
        ClipToBounds = true;
        SnapsToDevicePixels = true;
        IsManipulationEnabled = true;
        Children.Add(visuals);
        Children.Add(chrome);
        EnableZoomLabel();
        InitializeToolbar();
        displayedUndoState = UndoStateIdentity;
        Loaded += (_, _) => AttachChrome();
        Unloaded += (_, _) => DetachChrome();
    }

    protected override Size ArrangeOverride(Size arrangeSize)
    {
        var arranged = base.ArrangeOverride(arrangeSize);
        visuals.Arrange(new Rect(arrangeSize));
        return arranged;
    }

    protected override void OnRenderSizeChanged(SizeChangedInfo sizeInfo)
    {
        base.OnRenderSizeChanged(sizeInfo);
        if (!IsEditorMode && ScreenshotImage != null && boundarySnapDrawRect != CaptureDrawRect)
            ScheduleBoundarySnapIndexBuild();
        DrawAllLayers();
        RepositionToolbars();
    }

    public static double EditorDocumentMargin => 40;
    public virtual void LayoutEditorDocument(Size imageSize)
    {
        Width = imageSize.Width + EditorDocumentMargin * 2;
        Height = imageSize.Height + EditorDocumentMargin * 2;
    }

    public virtual bool UpdateCursorForChrome(Point point) => false;
    public virtual bool PointIsInSelection(Point viewPoint) => SelectionRect.Contains(viewPoint);
    public virtual void DrawEditorBackground(DrawingContext context) => context.DrawRectangle(Brushes.Transparent, null, Bounds);
    public virtual bool ShouldClipSelectionImage() => !IsEditorMode;
    public virtual bool ShouldDrawSelectionBorder() => !IsEditorMode;
    public virtual bool ShouldShowResolutionBox() => !IsEditorMode && !IsRecording;
    public virtual Point AdjustPointForEditor(Point point) => point;
    public virtual void ApplyEditorTransform(DrawingContext context) => context.PushTransform(Transform.Identity);
    public virtual bool ShouldAllowSelectionResize() => !IsEditorMode && !IsScrollCapturing;
    public virtual bool ShouldAllowNewSelection() => !IsRecording && !IsEditorMode;
    public virtual bool ShouldAllowDetach() => !IsEditorMode;
    public virtual bool HandleTopChromeClick(Point point) => false;

    public void Reset()
    {
        ReleaseMouseCapture();
        CancelTextEditing();
        ClosePopovers();
        intelligenceGeneration++;
        effectsGeneration++;
        StopMicLevelMonitor();
        beautifyToolbarTimer?.Stop();
        StopScrollCaptureMode();
        ResetSnapTargets();
        ClearSelection();
        ClearHistory();
        CaptureSourceImage = null;
        ScreenshotImage = null;
        SnappedWindowImage = null;
        AutoEnterRecordingMode = AutoOCRMode = AutoTranslateOverlayMode = false;
        AutoQuickSaveMode = AutoScrollCaptureMode = AutoConfirmMode = false;
        AutoTranslateOverlayLang = null;
        IsRecording = TranslateEnabled = IsTranslating = IsRecognizingText = false;
        runningWork.Clear();
        SessionRecordingFPS = SessionRecordingDelay = null;
        SessionRecordingOnStop = null;
        SessionHideRecordingHUD = null;
        ClearInteractionState();
        ResetToolSettings();
        ResetZoom();
        ResetStatus();
        DrawAllLayers();
    }

    public OverlayEditorState SnapshotEditorState() => new()
    {
        ScreenshotImage = ScreenshotImage,
        SelectionRect = SelectionRect,
        Annotations = [.. Annotations],
        UndoStack = [.. UndoStack],
        RedoStack = [.. RedoStack],
        CurrentTool = CurrentTool,
        CurrentColor = CurrentColor,
        CurrentStrokeWidth = CurrentStrokeWidth,
        CurrentMarkerSize = CurrentMarkerSize,
        CurrentNumberSize = CurrentNumberSize,
        NumberCounter = NumberCounter,
        BeautifyEnabled = BeautifyEnabled,
        BeautifyStyleIndex = BeautifyStyleIndex,
        EffectsPreset = EffectsPreset,
        EffectsBrightness = EffectsBrightness,
        EffectsContrast = EffectsContrast,
        EffectsSaturation = EffectsSaturation,
        EffectsSharpness = EffectsSharpness
    };
}
