namespace Winshot;

/// <summary>One OCR word with UTF-16 offsets and a rectangle in source pixels, origin at the top left.</summary>
public readonly record struct OCRWord(string Text, int Start, Rect Bounds);

/// <summary>One OCR line. All rectangles use source pixels and a top-left origin, including after resizing.</summary>
public sealed class OCRTextObservation(string text, Rect boundingBox, IReadOnlyList<OCRWord>? words = null)
{
    public string Text { get; } = text;
    public Rect BoundingBox { get; } = boundingBox;
    public IReadOnlyList<OCRWord> Words { get; } = words ?? [];

    /// <summary>Returns all word boxes touching the range. A missing box falls back to the entire line.</summary>
    public Rect? BoundingBoxFor(Range range)
    {
        var (start, length) = range.GetOffsetAndLength(Text.Length);
        if (length == 0) return null;
        Rect bounds = Rect.Empty;
        foreach (var word in Words)
            if (word.Start < start + length && start < word.Start + word.Text.Length)
                bounds.Union(word.Bounds);
        return bounds.IsEmpty ? null : bounds;
    }
}

public sealed record QRCodePayload(string Value, Rect? Bounds = null)
{
    public Uri? Url => Uri.TryCreate(Value.Trim(), UriKind.Absolute, out var url) &&
        url.Scheme is "http" or "https" && url.Host.Length > 0 ? url : null;
}

public sealed record OCRScanResult(string Text, IReadOnlyList<QRCodePayload> QrCodes)
{
    public string CopyText => string.IsNullOrWhiteSpace(Text) ? string.Join("\n", QrCodes.Select(code => code.Value)) : Text;
}
