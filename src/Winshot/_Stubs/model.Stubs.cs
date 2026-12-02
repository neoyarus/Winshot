namespace Winshot;

// STUB(overlay)
public abstract record UndoEntry
{
    public sealed record Added(Annotation Item) : UndoEntry;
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
