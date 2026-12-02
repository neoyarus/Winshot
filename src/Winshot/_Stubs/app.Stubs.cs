namespace Winshot;

// STUB(overlay)
public interface OverlayWindowControllerDelegate
{
    void OverlayDidCancel(OverlayWindowController controller);
    void OverlayDidConfirm(OverlayWindowController controller, BitmapSource? capturedImage, CaptureAnnotationData? annotationData);
    void OverlayDidRequestPin(OverlayWindowController controller, BitmapSource image, CaptureAnnotationData? annotationData, PinSource? source);
    void OverlayDidRequestOCR(OverlayWindowController controller, OCRScanResult result, BitmapSource? image);
    void OverlayDidRequestUpload(OverlayWindowController controller, BitmapSource image, CaptureAnnotationData? annotationData);
    void OverlayDidRequestStartRecording(OverlayWindowController controller, Rect rect, ScreenInfo screen);
    void OverlayDidRequestStopRecording(OverlayWindowController controller);
    void OverlayDidRequestScrollCapture(OverlayWindowController controller, Rect rect, ScreenInfo screen);
    void OverlayDidRequestStopScrollCapture(OverlayWindowController controller);
    void OverlayDidRequestCopyScrollCapture(OverlayWindowController controller) => OverlayDidRequestStopScrollCapture(controller);
    void OverlayDidRequestCancelScrollCapture(OverlayWindowController controller);
    void OverlayDidRequestToggleAutoScroll(OverlayWindowController controller);
    void OverlayDidRequestAccessibilityPermission(OverlayWindowController controller);
    void OverlayDidRequestInputMonitoringPermission(OverlayWindowController controller);
    void OverlayDidBeginSelection(OverlayWindowController controller);
    void OverlayDidChangeSelection(OverlayWindowController controller, Rect globalRect);
    void OverlayDidRemoteResizeSelection(OverlayWindowController controller, Rect globalRect);
    void OverlayDidFinishRemoteResize(OverlayWindowController controller, Rect globalRect);
    BitmapSource? OverlayCrossScreenImage(OverlayWindowController controller);
    BitmapSource? OverlayCrossScreenRawImage(OverlayWindowController controller) => null;
    void OverlayDidChangeSnapMode(OverlayWindowController controller);
    void OverlayDidRequestRestoreLastSelection(OverlayWindowController controller) { }
}

// STUB(overlay)
public sealed class OverlayWindowController(ScreenInfo screen)
{
    public ScreenInfo Screen { get; } = screen;
    public OverlayView OverlayView { get; } = new();
    public Window? OverlayWindow => null;
    public OverlayWindowControllerDelegate? OverlayDelegate { get; set; }
    public string? CapturedWindowTitle { get; set; }
    public string? CapturedAppName { get; set; }
    public BitmapSource? ScreenshotImage => null;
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
    public void SetScreenshot(BitmapSource image) { }
    public void SetWindowSnapshot(IReadOnlyList<WindowInfo> candidates) { }
    public void ShowOverlay() { }
    public void MakeKey() { }
    public void Dismiss() { }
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
public sealed class OverlayView
{
    public static void ResetRememberedTool() { }
    public Rect PixelSnappedSelectionRect => Rect.Empty;
    public BitmapSource CompositeSnappedWindow(BitmapSource image) => image;
}

// STUB(model)
public sealed class Annotation;

// STUB(model)
public sealed class CaptureEditState;

// STUB(model)
public static class EffectsMigration
{
    public static void RunIfNeeded() { }
}

// STUB(settings)
public sealed class HotkeyManager
{
    public enum HotkeySlot
    {
        CaptureArea = 1, CaptureFullScreen, RecordArea, RecordScreen, HistoryOverlay,
        CaptureOCR, QuickCapture, ScrollCapture, OpenFromClipboard, CaptureLastArea,
        PinFromClipboard, ClearHistory, RecordGIF,
    }

    public static HotkeyManager Shared { get; } = new();

    public void RegisterAll(Action captureArea, Action captureFullScreen, Action recordArea, Action recordScreen,
        Action historyOverlay, Action captureOCR, Action quickCapture, Action scrollCapture,
        Action openFromClipboard, Action captureLastArea, Action pinFromClipboard, Action clearHistory, Action recordGIF) { }

    public void Unregister() { }
    public static void ApplyMenuShortcut(HotkeySlot slot, NativeMenuItem item)
    {
        if (slot == HotkeySlot.CaptureArea) item.Shortcut = "Ctrl+Shift+X";
    }
}

// STUB(settings)
public static class KeyboardShortcutMatcher
{
    public static string? CurrentLayoutCharacter(uint keyCode) => null;
}

// STUB(settings)
public sealed class SettingsWindowController
{
    public Action? OnHotkeyChanged { get; set; }
    public void ShowWindow() { }
}

// STUB(editor)
public sealed class CountdownView : FrameworkElement
{
    public int Remaining { get; set; }
}

// STUB(editor)
public readonly record struct PinSource(Rect Rect, Point? ContentOrigin = null);

// STUB(editor)
public interface PinWindowControllerDelegate
{
    void PinWindowDidClose(PinWindowController controller);
}

// STUB(editor)
public sealed class PinWindowController
{
    public PinWindowController(BitmapSource image, PinSource? source = null) { }
    public PinWindowControllerDelegate? Delegate { get; set; }
    public void Show() { }
}

// STUB(editor)
public enum FloatingThumbnailCorner { BottomRight, BottomLeft, TopRight, TopLeft }

// STUB(editor)
public sealed class FloatingThumbnailStackPlan
{
    public FloatingThumbnailStackPlan(IReadOnlyList<string?> existingEntryIDs, string? newEntryID, bool stacking) { }
    public int? UpdateIndex => null;
    public IReadOnlyList<int> DismissIndices => [];
}

// STUB(editor)
public sealed class FloatingThumbnailController(BitmapSource image)
{
    public BitmapSource Image { get; } = image;
    public string? HistoryEntryID { get; set; }
    public CaptureAnnotationData? AnnotationData { get; set; }
    public bool CanUpdateInPlace => false;
    public bool IsSuspended => false;
    public bool ReturnsToStackOnNextEditorClose => false;
    public Rect WindowFrame => Rect.Empty;
    public Action? OnDismiss { get; set; }
    public Action? OnSuspended { get; set; }
    public Action? OnCopy { get; set; }
    public Action? OnSave { get; set; }
    public Action? OnSaveAs { get; set; }
    public Action? OnPin { get; set; }
    public Action? OnEdit { get; set; }
    public Action? OnUpload { get; set; }
    public Action<BitmapSource>? OnTransform { get; set; }
    public Action? OnOCR { get; set; }
    public Action? OnDelete { get; set; }
    public Action? OnCloseAll { get; set; }
    public Action? OnSaveAll { get; set; }
    public static Size CurrentThumbnailSize() => default;
    public void Show(Point origin, FloatingThumbnailCorner corner) { }
    public void HideWindow() { }
    public void ShowWindow() { }
    public void MoveTo(Point origin) { }
    public void Dismiss() { }
    public void UpdateImage(BitmapSource image, CaptureAnnotationData? annotationData = null) { }
    public void RestartAutoDismiss() { }
    public void EditorDidClose(Point? returnTo) { }
}

// STUB(editor)
public sealed class DetachedEditorWindowController
{
    public sealed class Hooks(Action<BitmapSource, CaptureAnnotationData?, string?>? onSaved = null, Action? onClose = null)
    {
        public Action<BitmapSource, CaptureAnnotationData?, string?>? OnSaved { get; } = onSaved;
        public Action? OnClose { get; } = onClose;
    }

    public static bool FocusEditor(string projectURL) => false;
    public static DetachedEditorWindowController Open(BitmapSource image, AnnotationTool? tool = null, Color? color = null, double? strokeWidth = null,
        List<Annotation>? annotations = null, string? historyEntryID = null, bool fromCapture = false,
        bool disableBeautify = false, CaptureEditState? editState = null, string? projectURL = null, Hooks? hooks = null) => new();
}

// STUB(editor)
public sealed class HistoryOverlayController
{
    public Action? OnDismiss { get; set; }
    public void Show() { }
    public void Dismiss() { }
}

// STUB(editor)
public sealed class UploadToastController
{
    public Action? OnDismiss { get; set; }
    public void Show(string status) { }
    public void Dismiss() { }
    public void ShowError(string message, bool asUploadFailure = true) { }
    public void ShowSuccess(string link, string deleteURL) { }
    public void UpdateProgress(double fraction) { }
}

// STUB(editor)
public static class MediaExportProgressController
{
    public static void Show(MediaExportCoordinator.Job job) { }
}

// STUB(services)
public sealed record HistoryEntry(string Id, int PixelWidth, int PixelHeight, string TimeAgoString, bool HasAnnotations);

// STUB(services)
public sealed class ScreenshotHistory
{
    public sealed record EditableCapture(BitmapSource RawImage, List<Annotation> Annotations, CaptureEditState? EditState);
    public static ScreenshotHistory Shared { get; } = new();
    public IReadOnlyList<HistoryEntry> Entries => [];
    public bool HasPendingWrites => false;
    public string? Add(BitmapSource image, BitmapSource? rawImage = null, List<Annotation>? annotations = null, CaptureEditState? editState = null) => null;
    public void UpdateEntry(string id, BitmapSource compositedImage, BitmapSource? rawImage, List<Annotation>? annotations, CaptureEditState? editState = null) { }
    public BitmapSource? LoadImage(HistoryEntry entry) => null;
    public BitmapSource? LoadThumbnail(HistoryEntry entry) => null;
    public EditableCapture? LoadEditableCapture(HistoryEntry entry) => null;
    public void RemoveEntry(string id) { }
    public void Clear() { }
}

// STUB(services)
public sealed class CaptureSound
{
    public static CaptureSound Shared { get; } = new();
    public void Play() { }
    public void WarmUp() { }
}

// STUB(services)
public static class ImageEncoder
{
    public enum Format { Png }
    public static Format CurrentFormat => Format.Png;
    public const string PngClipboardFormat = "PNG";
    public static string DibV5ClipboardFormat => DataFormats.GetDataFormat(17).Name;

    public sealed class PreparedImage
    {
        public PreparedImage(BitmapSource source, Format? format = null) { }
        public Format Format => Format.Png;
        public byte[]? Encode() => null;
    }

    public static void CopyToClipboard(BitmapSource image) { }
    internal static Task SetClipboard(DataObject data, Func<bool>? isCurrent = null) => Task.CompletedTask;
}

// STUB(services)
public static class ImageEncoderFormatExtensions
{
    extension(ImageEncoder.Format format)
    {
        public string FileExtension => "png";
    }
}

// STUB(services)
public static class ImageSaveService
{
    public static Action<string>? OnFailure { get; set; }

    public static void Save(BitmapSource image, SaveActionPreference? action = null, string? windowTitle = null,
        string? appName = null, int? panelLevel = null, Window? sheetWindow = null, bool activateApp = true,
        bool? copyPathToClipboard = null, Action<bool>? completion = null) => completion?.Invoke(false);

    public static void SaveToConfiguredFolder(BitmapSource image, string? windowTitle = null, string? appName = null,
        int? panelLevel = null, Window? sheetWindow = null, bool activateApp = true,
        bool? copyPathToClipboard = null, Action<bool>? completion = null) => completion?.Invoke(false);

    public static void ShowSavePanel(BitmapSource image, string? suggestedFilename = null, string? windowTitle = null,
        string? appName = null, int? panelLevel = null, Window? sheetWindow = null, bool activateApp = true,
        bool? copyPathToClipboard = null, Action<bool>? completion = null) => completion?.Invoke(false);

    public static void CreateSubfolders(string destination, string? below) { }

    extension(QuickCaptureMode mode)
    {
        public (bool CopyImage, bool Save, bool? CopyPath) ScrollCaptureDelivery(bool copyRequested) => default;
    }
}

// STUB(services)
public static class FilenameFormatter
{
    public const string UserDefaultsKey = "filenameTemplate";
    public const string DefaultTemplate = "Screenshot {date} at {time}";
    public const string RecordingUserDefaultsKey = "recordingFilenameTemplate";
    public const string RecordingNoAppUserDefaultsKey = "recordingFilenameTemplateNoApp";
    public const string DefaultRecordingTemplate = "Recording {date} at {time}";
    public static string? AppNameForTemplate(string? name) => name;
    public static string Format(string template, string? windowTitle = null,
        string? appName = null, int? index = null, DateTimeOffset? date = null, string fallback = DefaultTemplate) => "";
    public static List<string> FormatRelativePath(string template, string? noAppTemplate = null, string? windowTitle = null,
        string? appName = null, int? index = null, DateTimeOffset? date = null, string fallback = DefaultTemplate) => [];
}

// STUB(services)
public static class MacshotProjectFile
{
    public const string FileExtension = "winshot";
    public sealed class DecodedArchive;
    public abstract record Contents
    {
        public sealed record Editable(BitmapSource RawImage, List<Annotation> Annotations, CaptureEditState? EditState) : Contents;
        public sealed record Flattened(BitmapSource Image) : Contents;
    }
    public static bool IsProjectURL(string url) => false;
    public static DecodedArchive Decode(string contentsOf) => throw new NotImplementedException();
    public static Contents ContentsOf(DecodedArchive decoded) => throw new NotImplementedException();
}

// STUB(services)
public abstract record ClipboardPinResult
{
    public sealed record Image(BitmapSource Value) : ClipboardPinResult;
    public sealed record Unsupported : ClipboardPinResult;
}

// STUB(services)
public static class ClipboardPinService
{
    public static ClipboardPinResult Image(IDataObject item) => new ClipboardPinResult.Unsupported();
    public static Task<ClipboardPinResult> FromClipboard() => Task.FromResult<ClipboardPinResult>(new ClipboardPinResult.Unsupported());
}

// STUB(services)
public sealed class DeferredRestoration<T> where T : class
{
    public void Begin(IEnumerable<T> adding) { }
    public ulong? Schedule() => null;
    public void Remove(T item) { }
    public IReadOnlyList<T>? Take(ulong ifCurrent) => null;
    public IReadOnlyList<T> TakeNow() => [];
}

// STUB(services)
public sealed class ApplicationTerminationCoordinator
{
    public enum TerminateReply { TerminateNow, TerminateCancel }
    public TerminateReply Request(bool hasActiveWork, Func<Task> drain, Action terminate) => TerminateReply.TerminateNow;
    public static Task DrainPendingWork() => Task.CompletedTask;
}

// STUB(services)
public static class LaunchCleanup
{
    public static void RunAll() { }
}

// STUB(services)
public sealed class MediaExportCoordinator
{
    public sealed class Job;
    public static MediaExportCoordinator Shared { get; } = new();
    public bool HasActiveJobs => false;
    public Job Start(string title, string status, Func<MediaExportCancellation, Action<double>, Task> operation,
        Action<Exception?> completion) => new();
}

// STUB(services)
public sealed class MediaExportCancellation
{
    public bool IsCancelled => false;
    public void Check() { }
    public void BeginPublication() { }
}

// STUB(services)
public sealed class AtomicMediaSave : IDisposable
{
    public AtomicMediaSave(string destinationURL) { }
    public string StagingURL => throw new NotImplementedException();
    public void CopySource(string sourceURL, bool allowClone = true, Action? checkCancellation = null, Action<double>? progress = null) { }
    public void Commit(bool overwritingExisting = true, Action? beforePublish = null) { }
    public void Dispose() { }
}

// STUB(services)
public static class TmpScratchDirectory
{
    public static string MakeURL(string filename) => throw new NotImplementedException();
}

// STUB(intelligence)
public sealed record QRCodePayload(string Text);

// STUB(intelligence)
public sealed record OCRScanResult(string Text, IReadOnlyList<QRCodePayload> QrCodes)
{
    public string CopyText => Text;
}

// STUB(intelligence)
public static class VisionOCR
{
    public static void PerformTextAndQRCodeRecognition(BitmapSource cgImage, Action<OCRScanResult> completionHandler) =>
        completionHandler(new OCRScanResult("", []));
}

// STUB(intelligence)
public sealed class OCRResultController
{
    public OCRResultController(string text, BitmapSource? image, IReadOnlyList<QRCodePayload> qrCodes) { }
    public Action? OnClose { get; set; }
    public void Show() { }
    public void Close() { }
}

// STUB(intelligence)
public readonly record struct ImageUploadResult(string Link, string DeleteURL);

// STUB(intelligence)
public static class ImageUploader
{
    public static void Upload(BitmapSource image, Action<ImageUploadResult?, Exception?> completion) { }
}

// STUB(intelligence)
public sealed class GoogleDriveUploader
{
    public static GoogleDriveUploader Shared { get; } = new();
    public bool IsSignedIn => false;
    public void UploadImage(BitmapSource image, Action<string?, Exception?> completion, Action<double>? progress = null) { }
}

// STUB(intelligence)
public sealed class S3Uploader
{
    public static S3Uploader Shared { get; } = new();
    public bool IsConfigured => false;
    public void UploadImage(BitmapSource image, Action<string?, Exception?> completion, Action<double>? progress = null) { }
}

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

// STUB(studio-ui)
public static class VideoEditorWindowController
{
    public static void Open(string url, bool deleteOnClose = true, VideoExportSettings.Format? exportFormat = null) { }
}

// STUB(scroll)
public sealed class ScrollCaptureController
{
    public ScrollCaptureController(Rect captureRect, ScreenInfo screen) { }
    public List<IntPtr> ExcludedWindowIDs { get; set; } = [];
    public Action<int>? OnStripAdded { get; set; }
    public Action<BitmapSource>? OnPreviewUpdated { get; set; }
    public Action? OnAutoScrollStarted { get; set; }
    public Action? OnSessionCancelled { get; set; }
    public Action<BitmapSource?>? OnSessionDone { get; set; }
    public int StripCount => 0;
    public Size StitchedPixelSize => default;
    public bool AutoScrollActive => false;
    public bool IsActive => false;
    public bool CopyRequested => false;
    public Task StartSession()
    {
        OnSessionDone?.Invoke(null);
        return Task.CompletedTask;
    }
    public void StopSession() { }
    public void CopySession() { }
    public void CancelSession() { }
    public void ToggleAutoScroll() { }
}

// STUB(scroll)
public sealed class ScrollCapturePreviewPanel
{
    public static ScrollCapturePreviewPanel? Create(Rect captureRect, ScreenInfo screen, Window? overlayWindow = null) => null;
    public void OrderFrontRegardless() { }
    public void UpdatePreview(BitmapSource image) { }
    public void Close() { }
}
