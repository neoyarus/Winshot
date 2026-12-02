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

// STUB(model)
public class Annotation
{
    public AnnotationTool Tool { get; set; }
    public double StrokeWidth { get; set; }
    public bool ArrowReversed { get; set; }
    public LineStyle LineStyle { get; set; }
    public ArrowStyle ArrowStyle { get; set; }
    public RectFillStyle RectFillStyle { get; set; }
    public double RectCornerRadius { get; set; }
    public double LoupeMagnification { get; set; }
    public bool LoupeOutlineEnabled { get; set; }
    public Color? OutlineColor { get; set; }
    public bool IsCaptureStamp { get; set; }
    public double DimOpacity { get; set; }
    public CensorMode CensorMode { get; set; }
    public Rect BoundingRect => default;
    public Point StartPoint { get; set; }
    public Point EndPoint { get; set; }
    public BitmapSource? BakedBlurNSImage { get; set; }
    public Annotation Clone() => throw new NotImplementedException();
    public void BakeLoupe() { }
    public void BakePixelate() { }
    public void SyncLoupeSourceToMagnification() { }
}

// STUB(model)
public class TextEditingController
{
    public string FontFamily { get; set; } = "System";
    public bool Bold { get; set; }
    public bool Italic { get; set; }
    public bool Underline { get; set; }
    public bool Strikethrough { get; set; }
    public TextAlignment Alignment { get; set; }
    public double FontSize { get; set; } = 24;
    public bool BgEnabled { get; set; }
    public Color BgColor { get; set; } = Colors.Black;
    public bool OutlineEnabled { get; set; }
    public Color OutlineColor { get; set; } = Colors.White;
    public bool GlyphStrokeEnabled { get; set; }
    public Color GlyphStrokeColor { get; set; } = Colors.Black;
    public bool IsEditing { get; set; }

    public void ToggleBold() { }
    public void ToggleItalic() { }
    public void ToggleUnderline() { }
    public void ToggleStrikethrough() { }
    public void ApplyAlignment() { }
    public void ApplyFontSizeChange() { }
    public void ResizeToFit() { }
}

// STUB(model)
public static class HighlightToolHandler
{
    public const string DimOpacityKey = "highlightDimOpacity";
    public const string DashedBorderKey = "highlightBorderDashed";
}

// STUB(model)
public static class PresetColorPalette
{
    public static IReadOnlyList<Color> Colors => [];
}

// STUB(model)
public static class StampEmojis
{
    public static IReadOnlyList<(string Icon, IReadOnlyList<string> Emojis)> Categories => [];
    public static IReadOnlyList<string> Common => [];
    public static BitmapSource? RenderEmoji(string emoji, double size = 128) => null;
    public static void LoadStampImage(Action<BitmapSource> completion) { }
}

// STUB(model)
public static class EmojiCatalog
{
    public readonly record struct Entry(string Emoji, string Name);
    public static IReadOnlyList<Entry> All => [];
    public static IReadOnlyList<Entry> Search(string query, IReadOnlyList<Entry>? entries = null) => [];
}

// STUB(model)
public enum MeasureUnit { Millimeters, Centimeters, Meters, Inches, Feet }

// STUB(model)
public readonly record struct MeasureLength(double Value, MeasureUnit Unit);

// STUB(model)
public readonly record struct MeasureCalibration(double PointsPerUnit, MeasureUnit Unit)
{
    public static MeasureCalibration? FromReference(double referencePoints, MeasureLength length) => null;
    public double Length(double points) => 0;
}

// STUB(model)
public static class MeasureLengthParser
{
    public static MeasureLength? Parse(string text, MeasureUnit defaultUnit) => null;
}

// STUB(model)
public static class MeasureLengthFormatter
{
    public static string String(double value, MeasureUnit unit, System.Globalization.CultureInfo? locale = null) => "";
    public static string Decimal(double value, int digits, System.Globalization.CultureInfo? locale = null) => "";
}

// STUB(model)
public enum ImageEffectPreset { None = 0, Noir = 1, Mono = 2, Sepia = 3, Chrome = 4, Fade = 5, Instant = 6, Vivid = 7 }

// STUB(model)
public sealed record ImageEffectsConfig(ImageEffectPreset Preset = ImageEffectPreset.None, float Brightness = 0,
    float Contrast = 1, float Saturation = 1, float Sharpness = 0);

// STUB(model)
public static class ImageEffects
{
    public static BitmapSource? PresetSwatch(ImageEffectPreset preset, double size) => null;
}

// STUB(services)
public enum BeautifyMode { Window = 0, Rounded = 1 }

// STUB(services)
public class MeshGradientDef;

// STUB(services)
public sealed record BeautifyStyle(IReadOnlyList<(Color Color, double Location)> Stops, double Angle, MeshGradientDef? MeshDef = null);

// STUB(services)
public static class BeautifyRenderer
{
    public static IReadOnlyList<BeautifyStyle> Styles => [];
    public static BitmapSource? RenderMeshSwatch(MeshGradientDef mesh, double size) => null;
}

// STUB(settings)
public static class EditorCommandShortcutManager
{
    public enum Action { Undo, Redo }
    public static Action? ActionFor(KeyEventArgs e) => null;
}
