namespace Winshot;

public static class TranslationOverlay
{
    public static void Translate(BitmapSource screenshot, Rect selectionRect, Rect captureDrawRect,
        string targetLang, Action<string> onError, Action<List<Annotation>> completion) =>
        TranslateOverlay.Translate(screenshot, selectionRect, captureDrawRect, targetLang, onError, completion);
}

public static class TranslateOverlay
{
    public static async void Translate(BitmapSource screenshot, Rect selectionRect, Rect captureDrawRect,
        string targetLang, Action<string> onError, Action<List<Annotation>> completion)
    {
        if (!screenshot.IsFrozen) screenshot = (BitmapSource)screenshot.GetCurrentValueAsFrozen();
        void Dispatch(Action action)
        {
            if (Application.Current != null) MainThread.Async(action);
            else action();
        }

        (BitmapSource? Image, Rect Region) crop;
        try
        {
            crop = await Task.Run(() =>
            {
                var cropped = VisionOCR.CropSelection(screenshot, selectionRect, captureDrawRect, out var bounds);
                return (cropped, bounds);
            }).ConfigureAwait(false);
        }
        catch (Exception error)
        {
            Log.Debug($"Translation crop failed: {error.GetType().Name}");
            Dispatch(() => onError(L("Failed to process image")));
            return;
        }
        var (image, region) = crop;
        if (image == null) { Dispatch(() => onError(L("Failed to process image"))); return; }
        IReadOnlyList<OCRTextObservation> lines;
        try { lines = (await TextFinder.FindAsync(image, complete: true).ConfigureAwait(false)).Lines; }
        catch (Exception error) { Dispatch(() => onError(LF("OCR failed: %@", error.Message))); return; }
        var blocks = lines.Where(line => !line.BoundingBox.IsEmpty && !string.IsNullOrWhiteSpace(line.Text)).ToArray();
        if (blocks.Length == 0) { Dispatch(() => onError(L("No text found in selection."))); return; }
        try
        {
            var translations = await TranslationService.TranslateBatchAsync(blocks.Select(line => line.Text).ToArray(),
                targetLang).ConfigureAwait(false);
            var annotations = new List<Annotation>();
            var group = Guid.NewGuid();
            for (int i = 0; i < blocks.Length; i++)
            {
                var translated = translations[i].Trim();
                if (translated.Length == 0) continue;
                var box = VisionOCR.MapBox(blocks[i].BoundingBox, image, region);
                box.Inflate(1, 1);
                annotations.Add(new Annotation(AnnotationTool.TranslateOverlay, box.TopLeft, box.BottomRight,
                    SampleAverageColor(image, blocks[i].BoundingBox), 0)
                {
                    Text = translated,
                    FontSize = Math.Max(8, box.Height * 0.65),
                    GroupID = group,
                });
            }
            Dispatch(() => completion(annotations));
        }
        catch (Exception error) { Dispatch(() => onError(LF("Translation failed: %@", error.Message))); }
    }

    private static Color SampleAverageColor(BitmapSource image, Rect region)
    {
        int x = Math.Clamp((int)region.Left, 0, image.PixelWidth - 1);
        int y = Math.Clamp((int)region.Top, 0, image.PixelHeight - 1);
        int width = Math.Clamp((int)region.Width, 1, image.PixelWidth - x);
        int height = Math.Clamp((int)region.Height, 1, image.PixelHeight - y);
        var small = BitmapUtil.Resize(new CroppedBitmap(image, new Int32Rect(x, y, width, height)), 4, 4);
        var pixels = new byte[4 * 4 * 4];
        small.CopyPixels(pixels, 16, 0);
        int r = 0, g = 0, b = 0;
        for (int i = 0; i < pixels.Length; i += 4)
        {
            b += pixels[i];
            g += pixels[i + 1];
            r += pixels[i + 2];
        }
        return Color.FromRgb((byte)(r / 16), (byte)(g / 16), (byte)(b / 16));
    }
}
