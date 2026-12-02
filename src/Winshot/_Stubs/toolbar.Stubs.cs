namespace Winshot;

// STUB(overlay)
public partial class OverlayView : FrameworkElement
{
    public enum ColorPickerTarget { DrawColor, TextBg, TextOutline, TextGlyphStroke, AnnotationOutline, LoupeOutline }

    public bool IsEditorMode { get; set; }
    public AnnotationTool CurrentTool { get; set; }
    public IReadOnlyList<Annotation> Annotations => [];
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
    public MeasureCalibration? MeasureCalibration { get; set; }
    public bool CurrentMeasureInPoints { get; set; }
    public bool CurrentMeasureClampToSelection { get; set; }
    public double CurrentStampSize { get; set; } = 64;
    public BitmapSource? CurrentStampImage { get; set; }
    public string? CurrentStampEmoji { get; set; }
    public bool ShowBeautifyInOptionsRow { get; set; }
    public bool SelectionIsWindowSnap { get; set; }
    public bool BeautifyEnabled { get; set; }
    public BeautifyMode BeautifyMode { get; set; }
    public double BeautifyPadding { get; set; } = 48;
    public double BeautifyCornerRadius { get; set; } = 10;
    public double BeautifyShadowRadius { get; set; } = 20;
    public bool BeautifyBackgroundEnabled { get; set; } = true;
    public int BeautifyStyleIndex { get; set; }
    public double BeautifyBackgroundBlur { get; set; }
    public Action? OnContentChanged { get; set; }

    public double ActiveStrokeWidthForTool(AnnotationTool tool) => tool == AnnotationTool.Loupe ? 100 : 4;
    public void SetActiveStrokeWidth(double value, AnnotationTool tool) { }
    public void SetActiveStampSize(double value) { }
    public void SetActiveLoupeMagnification(double value) { }
    public void PushPropertyChangeUndo(Annotation annotation, Annotation snapshot) { }
    public void InvalidateLoupeCaches() { }
    public void InvalidateBeautifyPreview() { }
    public void UpdateCursorForCurrentTool() { }
    public void RebuildToolbarLayout() { }
    public void ApplyTextFormattingToSelectedAnnotations() { }
    public void ApplyTextBgOutlineToSelectedAnnotations() { }
    public void ApplyGlyphStrokeToLiveTextView() { }
    public void CancelTextEditing() { }
    public void CommitTextFieldIfNeeded() { }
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
}

// STUB(settings)
public static class EditorCommandShortcutManager
{
    public enum Action { Undo, Redo }
    public static Action? ActionFor(KeyEventArgs e) => null;
}
