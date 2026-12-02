using SkiaSharp;
using System.Windows.Controls;

namespace Winshot;

/// <summary>Decodes animated Quick Look previews off the dispatcher without retaining the entire animation.</summary>
internal static class EditorPreviewPlayback
{
    public static void Start(Window owner, Image image, string path)
    {
        var cancellation = new CancellationTokenSource();
        var token = cancellation.Token;
        owner.Closed += (_, _) => cancellation.Cancel();
        _ = Task.Run(async () =>
        {
            try
            {
                using var codec = SKCodec.Create(path);
                if (codec == null || codec.FrameCount < 2 || codec.Info.Width <= 0 || codec.Info.Height <= 0 ||
                    (long)codec.Info.Width * codec.Info.Height > 25_000_000) return;
                var info = new SKImageInfo(codec.Info.Width, codec.Info.Height, SKColorType.Bgra8888, SKAlphaType.Premul);
                using var pixels = new SKBitmap(info);
                var frames = codec.FrameInfo;
                int repetitions = codec.RepetitionCount;
                for (int repeat = 0; repetitions < 0 || repeat <= repetitions; repeat++)
                {
                    for (int i = 0; i < frames.Length; i++)
                    {
                        token.ThrowIfCancellationRequested();
                        var options = new SKCodecOptions { FrameIndex = i, PriorFrame = -1 };
                        if (codec.GetPixels(info, pixels.GetPixels(), pixels.RowBytes, options) != SKCodecResult.Success) return;
                        var bitmap = BitmapSource.Create(info.Width, info.Height, 96, 96, PixelFormats.Pbgra32, null,
                            pixels.GetPixels(), pixels.ByteCount, pixels.RowBytes);
                        bitmap.Freeze();
                        await image.Dispatcher.InvokeAsync(() => image.Source = bitmap, DispatcherPriority.Render, token);
                        await Task.Delay(Math.Max(20, frames[i].Duration == 0 ? 100 : frames[i].Duration), token);
                    }
                }
            }
            catch (OperationCanceledException) when (token.IsCancellationRequested) { }
            catch (Exception ex) { Log.Warn($"Animated preview unavailable: {ex.Message}"); }
        });
    }
}
