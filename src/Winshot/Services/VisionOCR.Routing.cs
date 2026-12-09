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
        // Windows OCR plus the text it dropped, in reading order (TextFinder falls back to OCR alone).
        var lines = (await TextFinder.FindAsync(image, complete: true, cancellationToken).ConfigureAwait(false)).Lines;
        return new OCRScanResult(string.Join("\n", lines.Select(line => line.Text)), await codes.ConfigureAwait(false));
    }
}
