namespace Winshot;

// STUB(overlay)
public abstract record UndoEntry
{
    public sealed record Added(Annotation Item) : UndoEntry;
}

// STUB(services)
public enum BeautifyMode { Window, Rounded }

// STUB(services)
public sealed class BeautifyConfig
{
    public BeautifyMode Mode { get; set; }
    public int StyleIndex { get; set; }
    public double Padding { get; set; }
    public double CornerRadius { get; set; }
    public double ShadowRadius { get; set; }
    public double BgRadius { get; set; }
    public bool IsWindowSnap { get; set; }
    public BitmapSource? CustomBackgroundImage { get; set; }
    public double BackgroundBlur { get; set; }
    public bool BackgroundEnabled { get; set; }
    public void PrepareBackgroundCache() { }
}

// STUB(intelligence)
public sealed record OCRTextObservation(string Text, Rect BoundingBox);

// STUB(intelligence)
public static class VisionOCR
{
    public static void PerformTextRecognition(BitmapSource image, Action<IReadOnlyList<OCRTextObservation>, Exception?> completionHandler, bool includeCharacterBoxes = false)
        => completionHandler([], null);
}

// STUB(intelligence)
public static class AutoRedactor
{
    public static void RedactAllText(BitmapSource screenshot, Rect selectionRect, Rect captureDrawRect, AnnotationTool redactTool,
        Color color, BitmapSource? sourceImage, Rect sourceImageBounds, Action<IReadOnlyList<Annotation>> completion)
        => completion([]);
}
