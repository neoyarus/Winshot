namespace Winshot;

public static partial class VisionOCR
{
    public static void PerformTextRecognition(BitmapSource cgImage,
        Action<IReadOnlyList<OCRTextObservation>, Exception?> completionHandler, bool includeCharacterBoxes = false) =>
        OCRServiceClient.Shared.Recognize(cgImage, includeCharacterBoxes, completionHandler);

    public static void PerformTextRecognition(BitmapSource cgImage, bool includeCharacterBoxes,
        Action<IReadOnlyList<OCRTextObservation>, Exception?> completion) =>
        PerformTextRecognition(cgImage, completion, includeCharacterBoxes);

    public static Task<IReadOnlyList<OCRTextObservation>> PerformTextRecognitionAsync(BitmapSource cgImage,
        IReadOnlyList<string>? preferredLanguages = null, CancellationToken cancellationToken = default) =>
        OCRServiceClient.Shared.RecognizeAsync(cgImage, preferredLanguages, cancellationToken);

    public static async void PerformTextAndQRCodeRecognition(BitmapSource cgImage, Action<OCRScanResult> completionHandler)
    {
        var result = await PerformTextAndQRCodeRecognitionAsync(cgImage).ConfigureAwait(false);
        completionHandler(result);
    }

    public static async Task<OCRScanResult> PerformTextAndQRCodeRecognitionAsync(BitmapSource cgImage,
        CancellationToken cancellationToken = default)
    {
        if (!cgImage.IsFrozen) cgImage = (BitmapSource)cgImage.GetCurrentValueAsFrozen();
        var image = cgImage;
        var codes = Task.Run(() => DetectQRCodes(image), cancellationToken);
        IReadOnlyList<OCRTextObservation> lines;
        try { lines = await PerformTextRecognitionAsync(image, cancellationToken: cancellationToken).ConfigureAwait(false); }
        catch (Exception error) when (!cancellationToken.IsCancellationRequested)
        {
            Log.Debug($"OCR failed: {error.GetType().Name}");
            lines = [];
        }
        return new OCRScanResult(string.Join("\n", lines.Select(line => line.Text)), await codes.ConfigureAwait(false));
    }
}
