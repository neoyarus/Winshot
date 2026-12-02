using System.Globalization;
using System.Text.RegularExpressions;

namespace Winshot;

public static class AutoRedactor
{
    public static IReadOnlyList<(string Key, string Label)> RedactTypeNames { get; } =
    [
        ("email", "Emails"), ("phone", "Phone Numbers"), ("ssn", "SSN"), ("credit_card", "Credit Cards"),
        ("cvv", "CVV Codes"), ("expiry", "Expiry Dates"), ("ipv4", "IP Addresses"), ("aws_key", "AWS Keys"),
        ("secret_assignment", "Secrets/Tokens"), ("hex_key", "Hex Keys"), ("bearer", "Bearer Tokens"),
    ];

    public static IReadOnlyList<(string Key, string Label)> RedactTypes => RedactTypeNames;

    private static readonly (string Name, Regex Pattern)[] SensitivePatterns = CreatePatterns();

    private static (string Name, Regex Pattern)[] CreatePatterns()
    {
        (string Name, string Pattern)[] patterns =
        [
            ("email", @"(?<![a-zA-Z0-9._%+\-])[a-zA-Z0-9._%+\-]+@[a-zA-Z0-9.\-]+\.[a-zA-Z]{2,}"),
            ("phone", @"(?:\+?1[-.\s]?)?(?:\(?\d{3}\)?[-.\s]?)\d{3}[-.\s]?\d{4}"),
            ("ssn", @"\b\d{3}[-\s]\d{2}[-\s]\d{4}\b"),
            ("credit_card", @"(?<!\d)\d{4}[-\s]*\d{4}[-\s]*\d{4}[-\s]*\d{1,7}(?!\d)"),
            ("credit_card", @"(?<!\d)\d{4}[-\s]*\d{6}[-\s]*\d{5}(?!\d)"),
            ("credit_card", @"(?<!\d)\d{4,6}(?:\s+\d{4,6}){2,4}(?!\d)"),
            ("cvv", @"(?:CVV|CVC|CSC|CCV)\s*:?\s*\d{3,4}"),
            ("expiry", @"\b(?:\d{2}[/\-]\d{2,4}|\d{4}[/\-]\d{2})\b"),
            ("ipv4", @"\b(?:\d{1,3}\.){3}\d{1,3}\b"),
            ("aws_key", @"\b(?:AKIA|ABIA|ACCA|ASIA)[0-9A-Z]{16}\b"),
            ("secret_assignment", @"(?:password|passwd|secret|token|api[_-]?key|access[_-]?key|private[_-]?key)\s*[:=]\s*\S+"),
            ("hex_key", @"\b[0-9a-fA-F]{32,}\b"),
            ("bearer", @"Bearer\s+[A-Za-z0-9\-._~+/]+=*"),
        ];
        return patterns.Select(pair => (
            pair.Name, new Regex(pair.Pattern, RegexOptions.IgnoreCase | RegexOptions.CultureInvariant | RegexOptions.Compiled)
        )).ToArray();
    }

    public static IReadOnlyList<(string Name, Range Range)> SensitiveMatches(string text) =>
        SensitiveMatches(text, Defaults.StringArray("enabledRedactTypes"));

    public static IReadOnlyList<(string Name, Range Range)> SensitiveMatches(string text, IReadOnlyCollection<string>? enabledTypes)
    {
        var found = new List<(string Name, Range Range)>();
        foreach (var (name, pattern) in SensitivePatterns)
        {
            if (enabledTypes != null && !enabledTypes.Contains(name)) continue;
            foreach (Match match in pattern.Matches(text))
            {
                if (name == "credit_card" && !IsCard(match.Value)) continue;
                found.Add((name, match.Index..(match.Index + match.Length)));
            }
        }
        return found;
    }

    public static bool ContainsSensitiveText(string text, IReadOnlyCollection<string>? enabledTypes = null) =>
        SensitiveMatches(text, enabledTypes).Count > 0;

    private static bool IsCard(string text)
    {
        int count = 0, sum = 0;
        for (int i = text.Length - 1; i >= 0; i--)
        {
            int digit = CharUnicodeInfo.GetDecimalDigitValue(text[i]);
            if (digit < 0) continue;
            if (count++ % 2 != 0)
                digit = digit * 2 > 9 ? digit * 2 - 9 : digit * 2;
            sum += digit;
        }
        if (count is >= 13 and <= 19 && sum % 10 == 0) return true;
        // The reference covers a 16-digit card when OCR drops the final digit.
        return count == 15 && Regex.IsMatch(text, @"^\d{4}[-\s]+\d{4}[-\s]+\d{4}[-\s]+\d{3}$");
    }

    public static void RedactPII(BitmapSource screenshot, Rect selectionRect, Rect captureDrawRect,
        AnnotationTool redactTool, Color color, BitmapSource? sourceImage, Rect sourceImageBounds,
        Action<List<Annotation>> completion)
    {
        var types = Defaults.StringArray("enabledRedactTypes");
        Redact(screenshot, selectionRect, captureDrawRect, redactTool, color, sourceImage, sourceImageBounds, completion, 2,
            async (image, region) =>
            {
                var observations = await VisionOCR.PerformTextRecognitionAsync(image).ConfigureAwait(false);
                var lines = observations.Select(line => new PIIRedactionPlanner.Line(line.Text,
                    VisionOCR.MapBox(line.BoundingBox, image, region))).ToArray();
                return PIIRedactionPlanner.Matches(lines, types).Select(match =>
                {
                    var line = observations[match.LineIndex];
                    return line.BoundingBoxFor(match.Range) ?? line.BoundingBox;
                }).Distinct().ToArray();
            });
    }

    public static void RedactAllText(BitmapSource screenshot, Rect selectionRect, Rect captureDrawRect,
        AnnotationTool redactTool, Color color, BitmapSource? sourceImage, Rect sourceImageBounds,
        Action<List<Annotation>> completion) =>
        Redact(screenshot, selectionRect, captureDrawRect, redactTool, color, sourceImage, sourceImageBounds, completion, 2,
            async (image, _) => (await VisionOCR.PerformTextRecognitionAsync(image).ConfigureAwait(false))
                .Select(line => line.BoundingBox).ToArray());

    public static void RedactFaces(BitmapSource screenshot, Rect selectionRect, Rect captureDrawRect,
        AnnotationTool redactTool, Color color, BitmapSource? sourceImage, Rect sourceImageBounds,
        Action<List<Annotation>> completion) =>
        Redact(screenshot, selectionRect, captureDrawRect, redactTool, color, sourceImage, sourceImageBounds, completion, 4,
            (image, _) => FaceDetection.DetectFacesAsync(image));

    public static void RedactPeople(BitmapSource screenshot, Rect selectionRect, Rect captureDrawRect,
        AnnotationTool redactTool, Color color, BitmapSource? sourceImage, Rect sourceImageBounds,
        Action<List<Annotation>> completion) =>
        Redact(screenshot, selectionRect, captureDrawRect, redactTool, color, sourceImage, sourceImageBounds, completion, 4,
            (image, _) => BackgroundRemover.DetectForegroundRegionsAsync(image));

    private static async void Redact(BitmapSource screenshot, Rect selectionRect, Rect captureDrawRect,
        AnnotationTool tool, Color color, BitmapSource? sourceImage, Rect sourceImageBounds,
        Action<List<Annotation>> completion, double padding,
        Func<BitmapSource, Rect, Task<IReadOnlyList<Rect>>> detect)
    {
        if (!screenshot.IsFrozen) screenshot = (BitmapSource)screenshot.GetCurrentValueAsFrozen();
        if (sourceImage is { IsFrozen: false }) sourceImage = (BitmapSource)sourceImage.GetCurrentValueAsFrozen();
        var mode = (CensorMode)Defaults.Integer("censorMode");
        if (!Enum.IsDefined(mode)) mode = CensorMode.Pixelate;
        var group = Guid.NewGuid();
        var annotations = new List<Annotation>();
        try
        {
            annotations = await Task.Run(async () =>
            {
                var result = new List<Annotation>();
                var image = VisionOCR.CropSelection(screenshot, selectionRect, captureDrawRect, out var region);
                if (image == null) return result;
                foreach (var bounds in await detect(image, region).ConfigureAwait(false))
                {
                    var box = VisionOCR.MapBox(bounds, image, region);
                    if (box.IsEmpty) continue;
                    box.Inflate(padding, padding);
                    var annotation = new Annotation(tool, box.TopLeft, box.BottomRight, color, 0)
                    {
                        GroupID = group, CensorMode = mode,
                    };
                    if (tool == AnnotationTool.Rectangle) annotation.RectFillStyle = RectFillStyle.Fill;
                    if (tool is AnnotationTool.Blur or AnnotationTool.Pixelate)
                    {
                        annotation.SourceImage = sourceImage;
                        annotation.SourceImageBounds = sourceImageBounds;
                    }
                    annotation.BakePixelate();
                    result.Add(annotation);
                }
                return result;
            }).ConfigureAwait(false);
        }
        catch (Exception error) { Log.Debug($"Automatic redaction failed: {error.GetType().Name}"); }
        if (Application.Current != null) MainThread.Async(() => completion(annotations));
        else completion(annotations);
    }
}
