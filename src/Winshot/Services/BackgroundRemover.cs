using Microsoft.ML.OnnxRuntime;
using Microsoft.ML.OnnxRuntime.Tensors;

namespace Winshot;

public static class BackgroundRemover
{
    internal const int InputSize = 1024;
    internal static readonly string ModelPath = Path.Combine(AppPaths.InstallDirectory, "Resources", "Models", "isnet-general-use.onnx");
    private static readonly DeviceSession Session = new(ModelPath, InferenceWork.Background);
    private static readonly SemaphoreSlim InferenceGate = new(1, 1);

    public static bool IsAvailable => File.Exists(ModelPath);

    /// <summary>Unloads the model from the GPU; the next removal loads it again.</summary>
    internal static async Task<bool> ReleaseGpuAsync(bool ifIdle = false)
    {
        await InferenceGate.WaitAsync().ConfigureAwait(false);
        try { return Session.ReleaseGpu(ifIdle); }
        finally { InferenceGate.Release(); }
    }

    /// <summary>The image at its own size with the background made transparent (macshot blends the
    /// Vision mask over a clear canvas of the original extent), or null when nothing is kept.</summary>
    public static async Task<BitmapSource?> RemoveBackgroundAsync(BitmapSource image,
        CancellationToken cancellationToken = default)
    {
        if (!image.IsFrozen) image = (BitmapSource)image.GetCurrentValueAsFrozen();
        var mask = await CreateMaskAsync(image, cancellationToken).ConfigureAwait(false);
        if (mask == null) return null;
        return await Task.Run(() =>
        {
            var scaled = BitmapUtil.Resize(mask.Bitmap, image.PixelWidth, image.PixelHeight);
            var alpha = BitmapUtil.GetBgraPixels(scaled, out _);
            var pixels = BitmapUtil.GetBgraPixels(image, out int stride);
            bool kept = false;
            for (int y = 0; y < image.PixelHeight; y++)
            {
                cancellationToken.ThrowIfCancellationRequested();
                for (int x = 0; x < image.PixelWidth; x++)
                {
                    int offset = y * stride + x * 4;
                    pixels[offset + 3] = (byte)((pixels[offset + 3] * alpha[offset] + 127) / 255);
                    kept |= pixels[offset + 3] != 0;
                }
            }
            if (!kept) return null;
            var result = BitmapSource.Create(image.PixelWidth, image.PixelHeight, image.DpiX, image.DpiY,
                PixelFormats.Bgra32, null, pixels, stride);
            result.Freeze();
            return result;
        }, cancellationToken).ConfigureAwait(false);
    }

    private sealed record Mask(byte[] Pixels, int Width, int Height)
    {
        public BitmapSource Bitmap => BitmapSource.Create(Width, Height, 96, 96, PixelFormats.Gray8, null, Pixels, Width);
    }

    private static async Task<Mask?> CreateMaskAsync(BitmapSource image, CancellationToken token)
    {
        if (!IsAvailable) return null;
        // ISNet has large working tensors. Each inference gets the session
        // to itself so concurrent editor actions cannot multiply peak memory.
        await InferenceGate.WaitAsync(token).ConfigureAwait(false);
        try { return await Task.Run(() => TryCreateMask(image, token), token).ConfigureAwait(false); }
        finally { InferenceGate.Release(); }
    }

    private static Mask? TryCreateMask(BitmapSource source, CancellationToken token)
    {
        try
        {
            token.ThrowIfCancellationRequested();
            var rgb = source.Format == PixelFormats.Bgr32 ? source : new FormatConvertedBitmap(source, PixelFormats.Bgr32, null, 0);
            var resized = BitmapUtil.Resize(rgb, InputSize, InputSize);
            var pixels = BitmapUtil.GetBgraPixels(resized, out _);
            int area = InputSize * InputSize;
            byte peak = 0;
            for (int i = 0; i < pixels.Length; i += 4)
                peak = Math.Max(peak, Math.Max(pixels[i], Math.Max(pixels[i + 1], pixels[i + 2])));
            float scale = 1f / Math.Max(peak, 1e-6f);
            var input = new DenseTensor<float>([1, 3, InputSize, InputSize]);
            var values = input.Buffer.Span;
            for (int i = 0; i < area; i++)
            {
                values[i] = pixels[i * 4 + 2] * scale - 0.5f;
                values[area + i] = pixels[i * 4 + 1] * scale - 0.5f;
                values[2 * area + i] = pixels[i * 4] * scale - 0.5f;
            }
            token.ThrowIfCancellationRequested();
            var (prediction, width, height) = Session.Run(session =>
            {
                var inputName = session.InputMetadata.Keys.First();
                var outputName = session.OutputMetadata.Keys.First();
                using var output = session.Run([NamedOnnxValue.CreateFromTensor(inputName, input)], [outputName]);
                var tensor = output.First().AsTensor<float>();
                int rows = tensor.Dimensions[^2], columns = tensor.Dimensions[^1];
                var values = tensor is DenseTensor<float> dense ? dense.Buffer.Span[..(columns * rows)].ToArray() :
                    tensor.Take(columns * rows).ToArray();
                return (values, columns, rows);
            });
            token.ThrowIfCancellationRequested();
            float min = float.PositiveInfinity, max = float.NegativeInfinity;
            foreach (float value in prediction)
            {
                min = Math.Min(min, value);
                max = Math.Max(max, value);
            }
            if (!float.IsFinite(max - min) || max <= min) return null;
            var mask = new byte[prediction.Length];
            for (int i = 0; i < mask.Length; i++)
                mask[i] = (byte)Math.Clamp((prediction[i] - min) / (max - min) * 255, 0, 255);
            return new Mask(mask, width, height);
        }
        catch (Exception error) when (!token.IsCancellationRequested)
        {
            Log.Debug($"Foreground mask failed: {error.GetType().Name}");
            return null;
        }
    }
}
