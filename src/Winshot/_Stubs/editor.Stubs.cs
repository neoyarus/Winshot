using System.Windows.Controls;

namespace Winshot;

// STUB(overlay)
public interface OverlayViewDelegate
{
    void OverlayViewDidRequestAddCapture() { }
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
