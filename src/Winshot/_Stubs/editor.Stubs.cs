using System.Windows.Controls;

namespace Winshot;

// STUB(overlay)
public interface OverlayViewDelegate
{
    void OverlayViewDidRequestAddCapture() { }
}

// STUB(overlay)
public class OverlayView : Canvas
{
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
public sealed record CaptureAnnotationData(BitmapSource RawImage, List<Annotation> Annotations, CaptureEditState? EditState = null);

// STUB(overlay)
public interface OverlayWindowControllerDelegate { }

// STUB(overlay)
public class OverlayWindowController(CapturedScreen capture)
{
    public OverlayWindowControllerDelegate? OverlayDelegate { get; set; }
    public ScreenInfo Screen => capture.Screen;
    public BitmapSource? ScreenshotImage => capture.Image;
    public void ShowOverlay() { }
    public void SetAutoConfirmMode() { }
    public void TearDown() { }
    public void ClearSelection() { }
    public void SetRemoteSelection(Rect rect, Rect fullRect = default) { }
    public void RefreshSnapMode() { }
}

// STUB(model)
public class Annotation
{
    public bool IsMovable => false;
    public Annotation Clone() => throw new NotImplementedException();
}

// STUB(model)
public sealed record CaptureEditState
{
    public bool HasEditableState => false;
    public ImageEffectPreset EffectsPreset => ImageEffectPreset.None;
    public float EffectsBrightness => 0;
    public float EffectsContrast => 1;
    public float EffectsSaturation => 1;
    public float EffectsSharpness => 0;
    public bool BeautifyEnabled => false;
    public BeautifyMode BeautifyMode => BeautifyMode.Window;
    public int BeautifyStyleIndex => 0;
    public double BeautifyPadding => 48;
    public double BeautifyCornerRadius => 10;
    public double BeautifyShadowRadius => 20;
    public double BeautifyBackgroundBlur => 0;
    public bool BeautifyBackgroundEnabled => true;
    public bool BeautifyIsWindowSnap => false;
    public BitmapSource? CustomBeautifyBackground => null;
    public byte[]? CustomBeautifyBackgroundPNG { get; init; }
    public MeasureCalibration? MeasureCalibration => null;
    public void NormalizeValues() { }
}

// STUB(model)
public sealed class MeasureCalibration;

// STUB(model)
public enum ImageEffectPreset { None }

// STUB(model)
public sealed record ImageEffectsConfig;

// STUB(model)
public static class ImageEffects
{
    public static BitmapSource Apply(BitmapSource image, ImageEffectsConfig config) => image;
}

// STUB(services)
public enum BeautifyMode { Window }

// STUB(services)
public sealed class BeautifyConfig;

// STUB(services)
public static class BeautifyRenderer
{
    public static BitmapSource Render(BitmapSource image, BeautifyConfig config) => image;
}

// STUB(services)
public class CaptureSound
{
    public static CaptureSound Shared { get; } = new();
    public void Play() { }
}

// STUB(services)
public static class ImageEncoder
{
    public static string FileExtension => "png";
    public static byte[]? Encode(BitmapSource image) => null;
    public static void CopyToClipboard(BitmapSource image) { }
}

// STUB(services)
public static class ImageSaveService
{
    public static void Save(BitmapSource image, Window? sheetWindow = null, Action<bool>? completion = null) => completion?.Invoke(false);
    public static void SaveToConfiguredFolder(BitmapSource image, Window? sheetWindow = null,
        bool? copyPathToClipboard = null, Action<bool>? completion = null) => completion?.Invoke(false);
    public static void ShowSavePanel(BitmapSource image, string? suggestedFilename = null, Window? sheetWindow = null,
        Action<bool>? completion = null) => completion?.Invoke(false);
}

// STUB(services)
public static class FilenameFormatter
{
    public const string UserDefaultsKey = "filenameTemplate";
    public const string DefaultTemplate = "Screenshot {date} at {time}";
    public static string Format(string template, DateTimeOffset? date = null) => "Screenshot";
    public static string DefaultImageFilename(string? windowTitle = null, int? index = null, string? fileExtension = null) =>
        "Screenshot." + (fileExtension ?? "png");
}

// STUB(services)
public static class TmpScratchDirectory
{
    public static string MakeURL(string filename) => throw new NotImplementedException();
}

// STUB(services)
public static class MacshotProjectFile
{
    public const string FileExtension = "winshot";
    public sealed class Snapshot
    {
        public Snapshot(BitmapSource rawImage, BitmapSource? flattenedImage, IReadOnlyList<Annotation> annotations, CaptureEditState? editState) { }
    }
    public static MediaExportCoordinator.Job Write(Snapshot snapshot, string url, Action<string?, Exception?>? completion = null) =>
        throw new NotImplementedException();
}

// STUB(services)
public static class ShareService
{
    public static Task Share(string path, IntPtr ownerHwnd) => Task.CompletedTask;
}

// STUB(services)
public sealed record HistoryEntry(string Id, string FileExtension, DateTimeOffset Timestamp, int PixelWidth, int PixelHeight,
    bool HasAnnotations = false, DateTimeOffset? LastEditedAt = null, BitmapSource? Thumbnail = null, string? Revision = null)
{
    public string TimeAgoString => L("just now");
}

// STUB(services)
public sealed class ScreenshotHistory
{
    public static ScreenshotHistory Shared { get; } = new();
    public const string DidChange = "macshot.screenshotHistoryDidChange";
    public int MaxEntries => 0;
    public IReadOnlyList<HistoryEntry> Entries => [];
    public sealed record EditableCapture(BitmapSource RawImage, List<Annotation> Annotations, CaptureEditState? EditState);
    public bool ContainsEntry(string id) => false;
    public string? Add(BitmapSource image, BitmapSource? rawImage = null, IReadOnlyList<Annotation>? annotations = null,
        CaptureEditState? editState = null, Action<bool>? completion = null) { completion?.Invoke(false); return null; }
    public void UpdateEntry(string id, BitmapSource compositedImage, BitmapSource? rawImage, IReadOnlyList<Annotation>? annotations,
        CaptureEditState? editState = null, Action<bool>? completion = null) => completion?.Invoke(false);
    public string FileURL(HistoryEntry entry) => "";
    public BitmapSource? LoadImage(HistoryEntry entry) => null;
    public EditableCapture? LoadEditableCapture(HistoryEntry entry) => null;
    public IReadOnlyList<string> PreviewURLs(HistoryEntry entry) => [];
    public void CopyEntry(int index) { }
    public void RemoveEntry(string id) { }
}

// STUB(services)
public static class HistoryImageSnapshot
{
    public static BitmapSource? Preview(IEnumerable<string> urls, int maximumPixels = 480) => null;
}

// STUB(services)
public sealed class MediaExportCoordinator
{
    public sealed class Job
    {
        public Guid Id => Guid.Empty;
        public string Title => "";
        public string Status => "";
        public double? Progress => null;
        public bool IsFinished => true;
        public bool IsCancelling => false;
        public bool CanCancel => false;
        public Action? OnChange { get; set; }
        public void Cancel() { }
    }
}

// STUB(intelligence)
public static class BackgroundRemover
{
    public static Task<BitmapSource?> RemoveBackgroundAsync(BitmapSource image, bool trim = true) =>
        Task.FromResult<BitmapSource?>(null);
}

// STUB(app)
public sealed partial class AppController
{
    public void ReturnFocusIfNeeded() { }
    public void ShowFloatingThumbnail(BitmapSource image, CaptureAnnotationData? annotationData = null, string? historyEntryID = null) { }
    public void RefreshThumbnail(string entryID, BitmapSource image, CaptureAnnotationData? annotationData = null) { }
    public void ShowFailureToast(string message) { }
    public void ShowPin(BitmapSource image, PinSource? source = null) { }
    public void UploadImage(BitmapSource image) { }
    public void RunOCR(BitmapSource image) { }
    public void ConfirmClearHistory() { }
}
