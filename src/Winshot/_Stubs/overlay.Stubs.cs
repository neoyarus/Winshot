using System.Windows.Controls;
using System.Windows.Controls.Primitives;

namespace Winshot;

// Temporary cross-area contracts. Remove this file when the owning areas are merged.

// STUB(model)
public interface TextEditingCanvas
{
    Point ViewToCanvas(Point point);
    Point CanvasToView(Point point);
    Color OpacityAppliedColor(AnnotationTool tool);
    double CurrentStrokeWidth { get; }
    List<Annotation> Annotations { get; set; }
    List<UndoEntry> UndoStack { get; set; }
    List<UndoEntry> RedoStack { get; set; }
    Color CurrentColor { get; }
}

// STUB(model)
public interface AnnotationCanvas
{
    Annotation? ActiveAnnotation { get; set; }
    Point SnapPoint(Point point, Annotation? excluding);
    void SetNeedsDisplay();
}

// STUB(model)
public interface AnnotationToolHandler
{
    AnnotationTool Tool { get; }
    Annotation? Start(Point point, AnnotationCanvas canvas);
    void Update(Point point, bool shiftHeld, AnnotationCanvas canvas);
    void Finish(AnnotationCanvas canvas);
    Cursor? CursorForCanvas(AnnotationCanvas canvas);
}

// STUB(model)
public abstract class OverlayStubToolHandler : AnnotationToolHandler
{
    public abstract AnnotationTool Tool { get; }
    public Annotation? Start(Point point, AnnotationCanvas canvas) => null;
    public void Update(Point point, bool shiftHeld, AnnotationCanvas canvas) { }
    public void Finish(AnnotationCanvas canvas) { }
    public Cursor? CursorForCanvas(AnnotationCanvas canvas) => null;
}

public sealed class PencilToolHandler : OverlayStubToolHandler { public override AnnotationTool Tool => AnnotationTool.Pencil; } // STUB(model)
public sealed class MarkerToolHandler : OverlayStubToolHandler
{
    public override AnnotationTool Tool => AnnotationTool.Marker;
    public double? TextLineHeight(Point point, AnnotationCanvas canvas) => null;
} // STUB(model)
public sealed class LineToolHandler : OverlayStubToolHandler { public override AnnotationTool Tool => AnnotationTool.Line; } // STUB(model)
public sealed class ArrowToolHandler : OverlayStubToolHandler { public override AnnotationTool Tool => AnnotationTool.Arrow; } // STUB(model)
public sealed class RectangleToolHandler : OverlayStubToolHandler { public override AnnotationTool Tool => AnnotationTool.Rectangle; } // STUB(model)
public sealed class FilledRectangleToolHandler : OverlayStubToolHandler { public override AnnotationTool Tool => AnnotationTool.FilledRectangle; } // STUB(model)
public sealed class EllipseToolHandler : OverlayStubToolHandler { public override AnnotationTool Tool => AnnotationTool.Ellipse; } // STUB(model)
public sealed class PixelateToolHandler : OverlayStubToolHandler { public override AnnotationTool Tool => AnnotationTool.Pixelate; } // STUB(model)
public sealed class LoupeToolHandler : OverlayStubToolHandler { public override AnnotationTool Tool => AnnotationTool.Loupe; } // STUB(model)
public sealed class MeasureToolHandler : OverlayStubToolHandler { public override AnnotationTool Tool => AnnotationTool.Measure; } // STUB(model)
public sealed class NumberToolHandler : OverlayStubToolHandler { public override AnnotationTool Tool => AnnotationTool.Number; } // STUB(model)
public sealed class StampToolHandler : OverlayStubToolHandler { public override AnnotationTool Tool => AnnotationTool.Stamp; } // STUB(model)
public sealed class HighlightToolHandler : OverlayStubToolHandler { public override AnnotationTool Tool => AnnotationTool.Highlight; } // STUB(model)

// STUB(model)
public class Annotation(AnnotationTool tool, Point startPoint, Point endPoint, Color color, double strokeWidth)
{
    public AnnotationTool Tool { get; } = tool;
    public Point StartPoint { get; set; } = startPoint;
    public Point EndPoint { get; set; } = endPoint;
    public Color Color { get; set; } = color;
    public double StrokeWidth { get; set; } = strokeWidth;
    public string? Text { get; set; }
    public int? Number { get; set; }
    public Guid? GroupID { get; set; }
    public List<Point>? Points { get; set; }
    public List<Point>? AnchorPoints { get; set; }
    public Point? ControlPoint { get; set; }
    public List<Point> Waypoints => AnchorPoints ?? [StartPoint, EndPoint];
    public Rect BoundingRect => new(StartPoint, EndPoint);
    public bool IsMovable => true;
    public bool SupportsRotation => false;
    public double Rotation { get; set; }
    public double FontSize { get; set; }
    public string? FontFamilyName { get; set; }
    public bool IsBold { get; set; }
    public bool IsItalic { get; set; }
    public bool IsUnderline { get; set; }
    public bool IsStrikethrough { get; set; }
    public TextAlignment TextAlignment { get; set; }
    public Rect TextDrawRect { get; set; }
    public Color? TextBgColor { get; set; }
    public Color? TextOutlineColor { get; set; }
    public Color? TextGlyphStrokeColor { get; set; }
    public Color? OutlineColor { get; set; }
    public MeasureCalibration? MeasureCalibration { get; set; }
    public bool MeasureInPoints { get; set; }
    public CensorMode CensorMode { get; set; }
    public BitmapSource? SourceImage { get; set; }
    public Rect SourceImageBounds { get; set; }
    public BitmapSource? StampImage { get; set; }
    public bool IsCaptureStamp { get; set; }
    public BitmapSource? BakedBlurNSImage { get; set; }
    public Rect? LoupeSourceRect { get; set; }
    public Rect LoupeLensSquareRect => BoundingRect;
    public bool LoupeOutlineEnabled { get; set; }
    public double LoupeMagnification { get; set; }

    public bool HitTest(Point point, double threshold = 8) => BoundingRect.Contains(point);
    public void Draw(DrawingContext context) { }
    public static void DrawHighlightDim(DrawingContext context, List<Annotation> list, Rect bounds, Annotation? extra = null) { }
    public Annotation Clone() => (Annotation)MemberwiseClone();
    public void CopyProperties(Annotation from) => (StartPoint, EndPoint, Color, StrokeWidth, Rotation) =
        (from.StartPoint, from.EndPoint, from.Color, from.StrokeWidth, from.Rotation);
    public void Move(double dx, double dy) { }
    public bool ReRenderTextImage() => false;
    public void BakePixelate() { }
    public void BakeLoupe() { }
    public void SyncLoupeSourceToMagnification() { }
}

// STUB(model)
public static class AnnotationSerializer
{
    public static byte[]? Encode(List<Annotation> annotations) => null;
    public static List<Annotation>? Decode(byte[] data, bool requireAll = false) => null;
}

// STUB(model)
public sealed class MeasureCalibration;

// STUB(model)
public sealed class TextEditingController
{
    public FrameworkElement? TextView => null;
    public bool IsEditing => false;
    public Annotation? EditingAnnotation { get; set; }
    public double FontSize { get; set; } = 20;
    public bool Bold { get; set; }
    public bool Italic { get; set; }
    public bool Underline { get; set; }
    public bool Strikethrough { get; set; }
    public TextAlignment Alignment { get; set; }
    public string FontFamily { get; set; } = "System";
    public Color BgColor { get; set; } = Colors.Black;
    public Color OutlineColor { get; set; } = Colors.White;
    public Color GlyphStrokeColor { get; set; } = Colors.Black;
    public bool BgEnabled { get; set; }
    public bool OutlineEnabled { get; set; }
    public bool GlyphStrokeEnabled { get; set; }
    public void Show(Canvas parent, Point canvasPoint, Color color, string? existingText, Rect existingFrame, TextEditingCanvas canvas) { }
    public void Edit(Canvas parent, Annotation annotation, TextEditingCanvas canvas) { }
    public void RestoreState(Annotation annotation) { }
    public void ApplyColorToLiveText(Color color) { }
    public void Commit(TextEditingCanvas canvas) { }
    public void Cancel(TextEditingCanvas canvas) { }
}

// STUB(model)
public sealed class ColorWheelRenderer
{
    public bool IsVisible { get; set; }
    public bool IsSticky { get; set; }
    public Color? HoveredColor => null;
    public void Show(Point point) => IsVisible = true;
    public void Dismiss() => IsVisible = false;
    public void UpdateHover(Point point) { }
    public void Draw(DrawingContext context, Color currentColor) { }
}

// STUB(model)
public static class StampEmojis
{
    public static IReadOnlyList<string> Common => [];
    public static BitmapSource? RenderEmoji(string emoji) => null;
}

// STUB(model)
public sealed class BoundarySnapIndex
{
    public readonly record struct Hit(double ViewPosition, int PixelBoundary, float Strength);
    public static BoundarySnapIndex? Build(BitmapSource image, Rect drawRect) => null;
    public Hit? NearestVertical(double viewX, double yMinView, double yMaxView, double radiusPoints) => null;
    public Hit? NearestHorizontal(double viewY, double xMinView, double xMaxView, double radiusPoints) => null;
}

// STUB(model)
public enum ImageEffectPreset { None }
public sealed record ImageEffectsConfig
{
    public ImageEffectPreset Preset { get; init; }
    public float Brightness { get; init; }
    public float Contrast { get; init; } = 1;
    public float Saturation { get; init; } = 1;
    public float Sharpness { get; init; }
    public bool IsIdentity => true;
}
public static class ImageEffects
{
    public static BitmapSource Apply(BitmapSource image, ImageEffectsConfig config) => image;
}

// STUB(model)
public sealed class CaptureEditState
{
    public int EffectsPresetRaw { get; init; }
    public float EffectsBrightness { get; init; }
    public float EffectsContrast { get; init; }
    public float EffectsSaturation { get; init; }
    public float EffectsSharpness { get; init; }
    public bool BeautifyEnabled { get; init; }
    public int BeautifyModeRaw { get; init; }
    public int BeautifyStyleIndex { get; init; }
    public double BeautifyPadding { get; init; }
    public double BeautifyCornerRadius { get; init; }
    public double BeautifyShadowRadius { get; init; }
    public bool BeautifyBackgroundEnabled { get; init; }
    public double BeautifyBackgroundBlur { get; init; }
    public bool BeautifyIsWindowSnap { get; init; }
    public byte[]? CustomBeautifyBackgroundPNG { get; init; }
    public MeasureCalibration? MeasureCalibration { get; init; }
    public bool HasEditableState => MeasureCalibration != null || BeautifyEnabled;
    public ImageEffectsConfig EffectsConfig => new();
    public BeautifyConfig BeautifyConfig() => new();
}

// STUB(toolbar)
public class ToolbarButtonView : FrameworkElement
{
    public ToolbarButtonAction? Action { get; set; }
    public float MicLevel { get; set; }
}

// STUB(toolbar)
public class ToolbarStripView(ToolbarStripView.Orientation orientation) : FrameworkElement
{
    public enum Orientation { Horizontal, Vertical }
    public List<ToolbarButtonView> ButtonViews { get; } = [];
    public bool PassesThrough { get; set; }
    public Action<ToolbarButtonAction>? OnClick { get; set; }
    public Action<ToolbarButtonAction, ToolbarButtonView>? OnRightClick { get; set; }
    public void SetButtons(List<ToolbarButton> buttons)
    {
        ButtonViews.Clear();
        ButtonViews.AddRange(buttons.Select(button => new ToolbarButtonView { Action = button.Action }));
        int length = Math.Max(0, buttons.Count * 34 + 6);
        Width = orientation == Orientation.Horizontal ? length : 40;
        Height = orientation == Orientation.Horizontal ? 40 : length;
    }
    public void UpdateState(List<ToolbarButton> buttons) { }
}

// STUB(toolbar)
public class ToolOptionsRowView : FrameworkElement
{
    public OverlayView? OverlayView { get; set; }
    public Annotation? EditingAnnotation => null;
    public double ContentWidth => 0;
    public void Rebuild(AnnotationTool tool) { }
    public void Rebuild(Annotation annotation) { }
    public void ClearEditingAnnotation() { }
    public void UpdateBeautifySwatch(int styleIndex) { }
    public void UpdateSwatchColors() { }
}

// STUB(toolbar)
public class ResolutionBoxView : FrameworkElement
{
    public enum EditedDimension { Width, Height, Both }
    public Action<int, int, EditedDimension>? OnCommit { get; set; }
    public Action? OnFinishEditing { get; set; }
    public Action<FrameworkElement>? OnPresets { get; set; }
    public Size PreferredSize => new(120, 26);
    public double DimensionsCenterX => PreferredSize.Width / 2;
    public void SetDimensions(int w, int h) { }
    public void SetActivePresetLabel(string? label) { }
}

// STUB(toolbar)
public static class PopoverHelper
{
    public enum Edge { Bottom }
    public static bool IsVisible => false;
    public static void Dismiss() { }
    public static bool ToggleClosedIfOpen() => false;
    public static void Show(FrameworkElement content, Size size, Rect rect, FrameworkElement view, Edge preferredEdge) { }
    public static void ShowAtPoint(FrameworkElement content, Size size, Point point, FrameworkElement parentView, Edge preferredEdge) { }
}

// STUB(toolbar)
public static class ForeignTextEditing { public static bool IsActive(Window? outside) => false; }

// STUB(toolbar)
public class ColorPickerView : FrameworkElement
{
    public Size PreferredSize => new(250, 240);
    public IReadOnlyList<Color> CustomColors { get; set; } = [];
    public int SelectedColorSlot { get; set; }
    public Action<Color>? OnColorChanged { get; set; }
    public Action<double>? OnOpacityChanged { get; set; }
    public Action<int>? OnCustomSlotSelected { get; set; }
    public Action<List<Color>>? OnCustomColorsChanged { get; set; }
    public void SetColor(Color color, double opacity) { }
    public void SaveToSelectedSlot(Color color) { }
}

// STUB(toolbar)
public class ListPickerView : FrameworkElement
{
    public sealed record Item(string Key, string Title, bool IsSelected);
    public Size PreferredSize => new(180, 160);
    public Action<string>? OnSelect { get; set; }
    public IReadOnlyList<Item> Items { get; set; } = [];
}

// STUB(toolbar)
public class GradientPickerView : FrameworkElement
{
    public GradientPickerView(int selectedIndex) { }
    public Size PreferredSize => new(240, 220);
    public Action<int>? OnSelect { get; set; }
    public Action? OnCustomImage { get; set; }
}

// STUB(toolbar)
public class EmojiPickerView : FrameworkElement
{
    public Size PreferredSize => new(280, 280);
    public Action<string>? OnSelectEmoji { get; set; }
}

// STUB(toolbar)
public class EffectsPickerView : FrameworkElement
{
    public EffectsPickerView(ImageEffectsConfig config) { }
    public Size PreferredSize => new(240, 280);
    public Action<ImageEffectsConfig>? OnConfigChanged { get; set; }
}

// STUB(toolbar)
public class MeasureScalePopoverView : FrameworkElement
{
    public MeasureScalePopoverView(double? referencePoints, double pixelsPerPoint, MeasureCalibration? current) { }
    public Size PreferredSize => new(260, 200);
    public Action<MeasureCalibration>? OnApply { get; set; }
    public Action? OnRemove { get; set; }
    public Action? OnDrawReference { get; set; }
}

// STUB(toolbar)
public abstract record ResolutionPreset(string Label)
{
    public sealed record Ratio(string Title, double Value) : ResolutionPreset(Title);
    public sealed record Resolution(string Title, int W, int H) : ResolutionPreset(Title);
    public double? AspectValue => this is Ratio ratio ? ratio.Value : null;
}
public static class ResolutionPresetCatalog
{
    public static List<ResolutionPreset> Ratios => [];
    public static List<ResolutionPreset> Resolutions => [];
}
public class ResolutionPresetsView : FrameworkElement
{
    public sealed record Row(string Title, bool IsSelected, Action Action);
    public IReadOnlyList<Row> RatioRows { get; set; } = [];
    public IReadOnlyList<Row> ResolutionRows { get; set; } = [];
    public bool KeepRatioOn { get; set; }
    public bool ShowsKeepRatioToggle { get; set; }
    public bool ShowsUnitSelector { get; set; }
    public bool ShowsAutoAdjustButton { get; set; }
    public int UnitIndex { get; set; }
    public Action<bool>? OnToggleKeepRatio { get; set; }
    public Action<int>? OnPickUnit { get; set; }
    public Action? OnAutoAdjust { get; set; }
    public Size PreferredSize => new(281, 280);
    public void Build() { }
}

// STUB(settings)
public static class ToolShortcutManager
{
    public static ToolbarButtonAction? LookupAction(string character) => null;
}
public static class KeyboardShortcutMatcher
{
    public static Key EventKey(KeyEventArgs e) => e.Key;
    public static ModifierKeys Modifiers(KeyEventArgs e) => e.KeyboardDevice.Modifiers;
    public static IReadOnlyList<string> ToolCharacters(KeyEventArgs e) => [];
    public static string? SemanticCharacter(KeyEventArgs e) => null;
}
public static class EditorCommandShortcutManager
{
    public enum Action { Undo, Redo }
    public static Action? ActionFor(KeyEventArgs e) => null;
}

// STUB(services)
public enum BeautifyMode { Window, Rounded }
public sealed record BeautifyConfig
{
    public BeautifyMode Mode { get; init; }
    public int StyleIndex { get; init; }
    public double Padding { get; init; }
    public double CornerRadius { get; init; }
    public double ShadowRadius { get; init; }
    public double BgRadius { get; init; }
    public bool IsWindowSnap { get; init; }
    public BitmapSource? CustomBackgroundImage { get; init; }
    public double BackgroundBlur { get; init; }
    public bool BackgroundEnabled { get; init; }
}
public sealed class BeautifyStyle;
public static class BeautifyRenderer
{
    public static IReadOnlyList<BeautifyStyle> Styles => [];
    public static BitmapSource Render(BitmapSource image, BeautifyConfig config) => image;
    public static Rect ContentRect(Size size, BeautifyConfig config) => new(size);
}
public static class ImageEncoder { public static void CopyToClipboard(BitmapSource image) { } }
public static class ImageSaveService
{
    public static void SaveToConfiguredFolder(BitmapSource image, string? windowTitle = null, string? appName = null,
        bool? copyPathToClipboard = null, Action<bool>? completion = null) => completion?.Invoke(false);
    public static void ShowSavePanel(BitmapSource image, string? windowTitle = null, string? appName = null,
        Window? sheetWindow = null, Action<bool>? completion = null) => completion?.Invoke(false);
}
public static class FilenameFormatter
{
    public static string? AppNameForTemplate(string? appName) => appName;
    public static string DefaultImageFilename(string? windowTitle) => "Capture.png";
}
public sealed class CaptureSound
{
    public static CaptureSound Shared { get; } = new();
    public void Play() { }
}
public static class ShareService
{
    public static Task Share(BitmapSource image, IntPtr ownerHwnd) => Task.CompletedTask;
}

// STUB(editor)
public sealed record PinSource(Rect Rect, Point? ContentOrigin = null);
public static class DetachedEditorWindowController
{
    public static void Open(BitmapSource image, AnnotationTool tool, Color color, double strokeWidth,
        List<Annotation> annotations, bool fromCapture = false, CaptureEditState? editState = null) { }
}

// STUB(intelligence)
public sealed class OCRScanResult;
public static class VisionOCR
{
    public static void PerformTextAndQRCodeRecognition(BitmapSource image, Action<OCRScanResult> completion) => completion(new OCRScanResult());
}
public static class BackgroundRemover
{
    public static Task<BitmapSource?> RemoveBackgroundAsync(BitmapSource image) => Task.FromResult<BitmapSource?>(null);
}
public static class TranslationService
{
    public static string TargetLanguage { get => "en"; set { } }
    public static IReadOnlyList<(string Code, string Name)> AvailableLanguages => [];
}
public static class TranslateOverlay
{
    public static void Translate(BitmapSource screenshot, Rect selectionRect, Rect captureDrawRect, string targetLang,
        Action<string> onError, Action<IReadOnlyList<Annotation>> completion) => completion([]);
}
public static class AutoRedactor
{
    public static IReadOnlyList<(string Key, string Label)> RedactTypeNames => [];
    public static void RedactPII(BitmapSource screenshot, Rect selectionRect, Rect captureDrawRect, AnnotationTool redactTool,
        Color color, BitmapSource? sourceImage, Rect sourceImageBounds, Action<IReadOnlyList<Annotation>> completion) => completion([]);
    public static void RedactAllText(BitmapSource screenshot, Rect selectionRect, Rect captureDrawRect, AnnotationTool redactTool,
        Color color, BitmapSource? sourceImage, Rect sourceImageBounds, Action<IReadOnlyList<Annotation>> completion) => completion([]);
    public static void RedactFaces(BitmapSource screenshot, Rect selectionRect, Rect captureDrawRect, AnnotationTool redactTool,
        Color color, BitmapSource? sourceImage, Rect sourceImageBounds, Action<IReadOnlyList<Annotation>> completion) => completion([]);
    public static void RedactPeople(BitmapSource screenshot, Rect selectionRect, Rect captureDrawRect, AnnotationTool redactTool,
        Color color, BitmapSource? sourceImage, Rect sourceImageBounds, Action<IReadOnlyList<Annotation>> completion) => completion([]);
}

// STUB(recording)
public class WebcamOverlay : Window
{
    public WebcamOverlay(ScreenInfo screen) { }
    public static Task<IReadOnlyList<Windows.Devices.Enumeration.DeviceInformation>> AvailableCameras() =>
        Task.FromResult<IReadOnlyList<Windows.Devices.Enumeration.DeviceInformation>>([]);
    public Action<Exception>? OnPreviewFailure { get; set; }
    public void StartPreview(string? deviceUID) { }
    public void StopPreview() { }
    public void SetDraggable(bool draggable) { }
    public void Configure(WebcamPosition position, double size, WebcamShape shape, Rect recordingRect, Point? freeCenter = null) { }
}
public enum WebcamPosition { BottomRight, BottomLeft, TopRight, TopLeft }
public enum WebcamShape { Circle, RoundedRect }
public static class WebcamSizeExtensions
{
    public const double MinPoints = 80, MaxPoints = 480;
    public static double SavedPoints => 120;
    public static void Save(double points) { }
}
public static class WebcamPlacement
{
    public static Point? SavedFreeCenter => null;
}

// STUB(scroll)
public class ScrollCaptureHUDPanel : Window
{
    public ScrollCaptureHUDView HudView { get; } = new();
    public void Position(Rect selectionRect, Window overlayWindow) { }
    public void Position(Rect captureRect, ScreenInfo screen) { }
}
public class ScrollCaptureHUDView : FrameworkElement
{
    public Action? OnStop { get; set; }
    public Action? OnToggleAutoScroll { get; set; }
    public void Update(int stripCount, Size pixelSize, double backingScale, int maxScrollHeight, bool autoScrolling) { }
}
