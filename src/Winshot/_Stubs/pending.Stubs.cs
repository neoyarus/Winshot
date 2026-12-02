using System.Windows.Controls;

namespace Winshot;

// STUB(overlay)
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

// STUB(overlay)
public abstract record UndoEntry
{
    public sealed record Added(Annotation Item) : UndoEntry;
}

// STUB(overlay)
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

// STUB(overlay)
public partial class OverlayView : Canvas
{
    public enum ColorPickerTarget { DrawColor, TextBg, TextOutline, TextGlyphStroke, AnnotationOutline, LoupeOutline }


    public TextEditingController TextEditor { get; } = new();
    public bool ArrowReversed { get; set; }
    public int PencilSmoothMode { get; set; }
    public bool PencilPressureEnabled { get; set; }
    public bool SmartMarkerEnabled { get; set; }
    public CensorMode CurrentCensorMode { get; set; }
    public LineStyle CurrentLineStyle { get; set; }
    public ArrowStyle CurrentArrowStyle { get; set; }
    public RectFillStyle CurrentRectFillStyle { get; set; }
    public double CurrentRectCornerRadius { get; set; }
    public double CurrentLoupeMagnification { get; set; } = 2;
    public bool CurrentLoupeOutlineEnabled { get; set; }
    public Color CurrentLoupeOutlineColor { get; set; } = Colors.White;
    public NumberFormat CurrentNumberFormat { get; set; }
    public int NumberStartAt { get; set; } = 1;
    public bool CurrentMeasureInPoints { get; set; }
    public bool CurrentMeasureClampToSelection { get; set; }
    public double CurrentStampSize { get; set; } = 64;
    public BitmapSource? CurrentStampImage { get; set; }
    public string? CurrentStampEmoji { get; set; }
    public bool ShowBeautifyInOptionsRow { get; set; }

    public double ActiveStrokeWidthForTool(AnnotationTool tool) => tool == AnnotationTool.Loupe ? 100 : 4;
    public void SetActiveStrokeWidth(double value, AnnotationTool tool) { }
    public void SetActiveStampSize(double value) { }
    public void SetActiveLoupeMagnification(double value) { }
    public void PushPropertyChangeUndo(Annotation annotation, Annotation snapshot) { }
    public void InvalidateLoupeCaches() { }
    public void InvalidateBeautifyPreview() { }
    public void UpdateCursorForCurrentTool() { }
    public void ApplyTextFormattingToSelectedAnnotations() { }
    public void ApplyTextBgOutlineToSelectedAnnotations() { }
    public void ApplyGlyphStrokeToLiveTextView() { }
    public void CancelTextEditing() { }
    public void BeginMeasureScale(FrameworkElement? anchorView = null) { }
    public void ShowEmojiPopover(FrameworkElement? anchorView = null) { }
    public void ShowColorPickerPopover(ColorPickerTarget target, FrameworkElement? anchorView = null, Rect anchorRect = default) { }
    public void ShowRedactTypePopover(Rect anchorRect, FrameworkElement? anchorView = null) { }
    public void ShowBeautifyGradientPopover(FrameworkElement? anchorView = null) { }
    public void SetBeautifyEnabled(bool enabled) { }
    public void PerformRedactAllText() { }
    public void PerformAutoRedact() { }
    public void PerformRedactFaces() { }
    public void PerformRedactPeople() { }

    public static void ResetRememberedTool() { }
    public Rect PixelSnappedSelectionRect => Rect.Empty;
    public BitmapSource CompositeSnappedWindow(BitmapSource image) => image;

    public static double EditorDocumentMargin => 40;
    public virtual bool IsEditorMode => false;
    public virtual bool IsInsideScrollView => false;
    public virtual Rect CaptureDrawRect => SelectionRect;
    public virtual bool ShouldClipSelectionImage() => true;
    public virtual bool ShouldDrawSelectionBorder() => true;
    public virtual bool ShouldShowResolutionBox() => true;
    public virtual bool ShouldAllowSelectionResize() => true;
    public virtual bool ShouldAllowNewSelection() => true;
    public virtual bool ShouldAllowDetach() => true;
    public virtual bool PointIsInSelection(Point point) => false;
    public virtual Point AdjustPointForEditor(Point point) => point;
    public virtual void ApplyEditorTransform(DrawingContext context) => context.PushTransform(Transform.Identity);
    public virtual void DrawEditorBackground(DrawingContext context) { }
    protected override void OnRender(DrawingContext context)
    {
        base.OnRender(context);
        DrawEditorBackground(context);
    }

    public virtual void LayoutEditorDocument(Size imageSize)
    {
        Width = imageSize.Width + 2 * EditorDocumentMargin;
        Height = imageSize.Height + 2 * EditorDocumentMargin;
    }

    public BitmapSource? ScreenshotImage { get; set; }
    public Rect SelectionRect { get; private set; }
    public OverlayViewDelegate? OverlayDelegate { get; set; }
    public Panel? ChromeParentView { get; set; }
    public AnnotationTool CurrentTool { get; set; }
    public Color CurrentColor { get; set; }
    public double CurrentStrokeWidth { get; set; }
    public ImageEffectPreset EffectsPreset { get; set; }
    public float EffectsBrightness { get; set; }
    public float EffectsContrast { get; set; }
    public float EffectsSaturation { get; set; }
    public float EffectsSharpness { get; set; }
    public bool BeautifyEnabled { get; set; }
    public BeautifyMode BeautifyMode { get; set; }
    public int BeautifyStyleIndex { get; set; }
    public double BeautifyPadding { get; set; }
    public double BeautifyCornerRadius { get; set; }
    public double BeautifyShadowRadius { get; set; }
    public double BeautifyBackgroundBlur { get; set; }
    public bool BeautifyBackgroundEnabled { get; set; }
    public bool SelectionIsWindowSnap { get; set; }
    public BitmapSource? CustomBeautifyBackground { get; set; }
    public MeasureCalibration? MeasureCalibration { get; set; }
    public BeautifyConfig BeautifyConfig => new();
    public bool EffectsActive => false;
    public ImageEffectsConfig EffectsConfig => new();
    public Guid UndoStateIdentity { get; }
    public List<Annotation> Annotations { get; } = [];
    public Action? OnContentChanged { get; set; }
    public void Reset() { }
    public virtual void EditorZoom(double factor, Point cursorInWindow, bool animated = false) { }
    public virtual void ResetZoom() { }
    public void ApplySelection(Rect rect) { SelectionRect = rect; InvalidateVisual(); }
    public void SetAnnotations(List<Annotation> annotations) { }
    public void RefreshEffectsPreview() { }
    public CaptureEditState CaptureEditState() => new();
    public void EnsureCustomBeautifyBackgroundLoaded() { }
    public void CommitTextFieldIfNeeded() { }
    public void RebuildToolbarLayout() { }
    public void FlipImageHorizontally() { }
    public void FlipImageVertically() { }
    public void AddCaptureImage(BitmapSource image) { }
    public bool PointHitsAnnotationInteraction(Point point) => false;
    public BitmapSource? CaptureSelectedRegion() => ScreenshotImage;
    public BitmapSource? CaptureSelectedRegionRaw() => ScreenshotImage;
}

// STUB(overlay)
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

// STUB(overlay)
public sealed class OverlayWindowController(ScreenInfo screen)
{
    public OverlayWindowController(CapturedScreen capture) : this(capture.Screen) => SetScreenshot(capture.Image);

    public ScreenInfo Screen { get; } = screen;
    public OverlayView OverlayView { get; } = new();
    public OverlayWindow? OverlayWindow => null;
    public OverlayWindowControllerDelegate? OverlayDelegate { get; set; }
    public string? CapturedWindowTitle { get; set; }
    public string? CapturedAppName { get; set; }
    public BitmapSource? ScreenshotImage => OverlayView.ScreenshotImage;
    public IntPtr WindowNumber => IntPtr.Zero;
    public Rect SelectionRect => Rect.Empty;
    public Rect RemoteSelectionRect => Rect.Empty;
    public bool HasSelection => false;
    public int? SessionRecordingFPS => null;
    public string? SessionRecordingOnStop => null;
    public int? SessionRecordingDelay => null;
    public bool? SessionHideRecordingHUD => null;
    public string? ResolvedAppName() => null;
    public WebcamOverlay? DetachWebcamPreview() => null;
    public void WarmPanel() { }
    public void TearDown() { }
    public void SetScreenshot(BitmapSource image) => OverlayView.ScreenshotImage = image;
    public void SetWindowSnapshot(IReadOnlyList<WindowInfo> candidates) { }
    public void ShowOverlay() { }
    public void MakeKey() { }
    public void Dismiss() { }
    public void SetAutoConfirmMode() { }
    public void SetAutoRecordMode() { }
    public void SetAutoOCRMode() { }
    public void SetAutoTranslateOverlayMode(string? targetLang) { }
    public void ClearAutoTranslateOverlayMode() { }
    public void SetAutoQuickSaveMode() { }
    public void SetAutoScrollCaptureMode() { }
    public void ApplyFullScreenSelection() { }
    public void EnterRecordingMode() { }
    public void AutoStartRecording() { }
    public void ApplySelection(Rect rect) { }
    public void ClearSelection() { }
    public void SetRemoteSelection(Rect rect, Rect fullRect = default) { }
    public void RefreshSnapMode() { }
    public void SetScrollCaptureState(bool isActive, int stripCount = 0, Size pixelSize = default, int maxHeight = 0) { }
    public void UpdateScrollCaptureProgress(int stripCount, Size pixelSize, int maxHeight, bool autoScrolling = false) { }
}

// STUB(overlay)
public sealed record CaptureAnnotationData(BitmapSource RawImage, List<Annotation> Annotations, CaptureEditState? EditState = null);

// STUB(overlay)
public sealed class OverlayWindow : Window;

// STUB(recording)
public sealed class RecordingEngine
{
    public Action<int>? OnProgress { get; set; }
    public Action<string?, Exception?>? OnCompletion { get; set; }
    public Action<bool>? OnPauseChanged { get; set; }
    public Action<CursorTelemetryRecorder>? OnTelemetryStarted { get; set; }
    public Action? OnCameraFinished { get; set; }
    public VideoCameraRecorder? CameraRecorder { get; set; }

    public void StartRecording(Rect rect, ScreenInfo screen, int? fpsOverride = null, List<IntPtr>? excludeWindowNumbers = null,
        bool editablePointer = false, IntPtr? cameraWindowID = null, string? appName = null) =>
        OnCompletion?.Invoke(null, new NotImplementedException());
    public void StopRecording() { }
    public void PauseRecording() { }
    public void ResumeRecording() { }
}

// STUB(recording)
public sealed class CursorTelemetryRecorder
{
    public void RecordKey(bool down, ushort keyCode, uint modifiers, string? characters) { }
}

// STUB(recording)
public sealed class RecordingHUDPanel : Window
{
    public bool UserHasDragged => false;
    public Action? OnStopRecording { get; set; }
    public Action? OnPauseRecording { get; set; }
    public Action? OnResumeRecording { get; set; }
    public void SetPaused(bool paused) { }
    public void Update(int elapsedSeconds) { }
    public void PositionOnScreen(Rect relativeTo, ScreenInfo screen) { }
}

// STUB(recording)
public sealed class SelectionBorderOverlay : Window
{
    public SelectionBorderOverlay(ScreenInfo screen) { }
    public void SetSelectionRect(Rect rect) { }
}

// STUB(recording)
public sealed class MouseHighlightOverlay : Window
{
    public MouseHighlightOverlay(ScreenInfo screen) { }
    public void StartMonitoring() { }
    public void StopMonitoring() { }
}

// STUB(recording)
public sealed class KeystrokeOverlay : Window
{
    public KeystrokeOverlay(ScreenInfo screen) { }
    public Action<ushort, uint, string>? OnKey { get; set; }
    public void SetRecordingRect(Rect rect) { }
    public void StartMonitoring() { }
    public void StopMonitoring() { }
}

// STUB(recording)
public enum WebcamShape { Circle, RoundedRect }

// STUB(recording)
public enum WebcamPosition { BottomRight, BottomLeft, TopRight, TopLeft }

// STUB(recording)
public static class WebcamSizeExtensions
{
    public static double SavedPoints => 0;
}

// STUB(recording)
public static class WebcamPlacement
{
    public static WebcamPosition SavedPosition => WebcamPosition.BottomRight;
    public static Point? SavedFreeCenter => null;
}

// STUB(recording)
public sealed class WebcamOverlay : Window
{
    public WebcamOverlay(ScreenInfo screen) { }
    public Action<Rect>? OnFrameChanged { get; set; }
    public Action<Exception>? OnPreviewFailure { get; set; }
    public void Configure(WebcamPosition position, double size, WebcamShape shape, Rect recordingRect, Point? freeCenter = null) { }
    public void StartPreview(string? deviceUID) { }
    public void StopPreview() { }
    public void SetDraggable(bool draggable) { }
    public bool StartFrameTap(Action<BitmapSource, double> handler) => false;
    public void StopFrameTap() { }
}

// STUB(recording)
public sealed class VideoCameraRecorder
{
    public void Append(BitmapSource sample, double hostTime) { }
    public void RecordPlacement(Rect frame, Rect bounds, double? hostTime = null) { }
}

// STUB(recording)
public static class RecordingSessionStore
{
    public static string RootURL => AppPaths.RecordingsDirectory;
}

// STUB(recording)
public sealed class AudioMergeController
{
    public void Show(string url, Action<string> completion) => completion(url);
}

// STUB(recording)
public static class MicrophoneDeviceSelection
{
    public static void RepairLegacyPreference() { }
}

// STUB(recording)
public static class RecordingGIFConverter
{
    public static Task Convert(string source, string output, int fps, double scale, CancellationToken cancellation = default,
        Action<double>? progress = null) =>
        Task.FromException(new NotImplementedException());
}

// STUB(studio-engine)
public sealed class VideoExportSettings
{
    public const string GifFPSKey = "gifExportFPS";
    public enum Format { Gif }
}

// STUB(studio-engine)
public static class VideoSourceSnapshot
{
    public static int RemoveAbandonedTemporaryCopies() => 0;
}

// STUB(studio-ui)
public static class VideoEditorWindowController
{
    public static void Open(string url, bool deleteOnClose = true, VideoExportSettings.Format? exportFormat = null) { }
}
