using Windows.Graphics.Imaging;
using Windows.Media.FaceAnalysis;

namespace Winshot;

public static class FaceDetection
{
    public static Task<IReadOnlyList<Rect>> DetectFacesAsync(BitmapSource image, CancellationToken cancellationToken = default)
    {
        if (!image.IsFrozen) image = (BitmapSource)image.GetCurrentValueAsFrozen();
        return Task.Run<IReadOnlyList<Rect>>(async () =>
        {
            if (!FaceDetector.IsSupported) return [];
            using var bgra = VisionOCR.CreateSoftwareBitmap(image);
            using var gray = SoftwareBitmap.Convert(bgra, BitmapPixelFormat.Gray8);
            var detector = await FaceDetector.CreateAsync().AsTask(cancellationToken).ConfigureAwait(false);
            var faces = await detector.DetectFacesAsync(gray).AsTask(cancellationToken).ConfigureAwait(false);
            return faces.Select(face => face.FaceBox).Select(box => new Rect(box.X, box.Y, box.Width, box.Height)).ToArray();
        }, cancellationToken);
    }
}
