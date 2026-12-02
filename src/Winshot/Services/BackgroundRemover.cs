using Microsoft.ML.OnnxRuntime;
using Microsoft.ML.OnnxRuntime.Tensors;

namespace Winshot;

public static class BackgroundRemover
{
    private const int InputSize = 1024;
    private static readonly string ModelPath = Path.Combine(AppPaths.InstallDirectory, "Resources", "Models", "isnet-general-use.onnx");
    private static readonly Lazy<InferenceSession> Session = new(() => new InferenceSession(ModelPath));
    private static readonly SemaphoreSlim InferenceGate = new(1, 1);

    public static bool IsAvailable => File.Exists(ModelPath);

    public static async Task<BitmapSource?> RemoveBackgroundAsync(BitmapSource image, bool trim = true,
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
            int left = image.PixelWidth, top = image.PixelHeight, right = -1, bottom = -1;
            for (int y = 0; y < image.PixelHeight; y++)
            {
                cancellationToken.ThrowIfCancellationRequested();
                for (int x = 0; x < image.PixelWidth; x++)
                {
                    int offset = y * stride + x * 4;
                    pixels[offset + 3] = (byte)((pixels[offset + 3] * alpha[offset] + 127) / 255);
                    if (pixels[offset + 3] == 0) continue;
                    left = Math.Min(left, x);
                    right = Math.Max(right, x);
                    top = Math.Min(top, y);
                    bottom = y;
                }
            }
            if (right < left) return null;
            var result = BitmapSource.Create(image.PixelWidth, image.PixelHeight, image.DpiX, image.DpiY,
                PixelFormats.Bgra32, null, pixels, stride);
            result.Freeze();
            return trim ? BitmapUtil.Crop(result, new Int32Rect(left, top, right - left + 1, bottom - top + 1)) : result;
        }, cancellationToken).ConfigureAwait(false);
    }

    public static Task<BitmapSource?> RemoveBackground(BitmapSource image) => RemoveBackgroundAsync(image);

    public static async void RemoveBackground(BitmapSource image, Action<BitmapSource?> completion, bool trim = true)
    {
        BitmapSource? output = null;
        try { output = await RemoveBackgroundAsync(image, trim).ConfigureAwait(false); }
        catch (Exception error) { Log.Debug($"Background removal failed: {error.GetType().Name}"); }
        if (Application.Current != null) MainThread.Async(() => completion(output));
        else completion(output);
    }

    /// <summary>Connected foreground regions in top-left source pixel coordinates.</summary>
    public static async Task<IReadOnlyList<Rect>> DetectForegroundRegionsAsync(BitmapSource image,
        CancellationToken cancellationToken = default)
    {
        if (!image.IsFrozen) image = (BitmapSource)image.GetCurrentValueAsFrozen();
        var mask = await CreateMaskAsync(image, cancellationToken).ConfigureAwait(false);
        if (mask == null) return [];
        return await Task.Run(() => FindRegions(mask, image.PixelWidth, image.PixelHeight, cancellationToken),
            cancellationToken).ConfigureAwait(false);
    }

    private sealed record Mask(byte[] Pixels, int Width, int Height)
    {
        public BitmapSource Bitmap => BitmapSource.Create(Width, Height, 96, 96, PixelFormats.Gray8, null, Pixels, Width);
    }

    private static async Task<Mask?> CreateMaskAsync(BitmapSource image, CancellationToken token)
    {
        if (!IsAvailable) return null;
        // ISNet has large working tensors. Each inference gets the CPU session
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
            var session = Session.Value;
            token.ThrowIfCancellationRequested();
            var inputName = session.InputMetadata.Keys.First();
            var outputName = session.OutputMetadata.Keys.First();
            using var output = session.Run([NamedOnnxValue.CreateFromTensor(inputName, input)], [outputName]);
            token.ThrowIfCancellationRequested();
            var tensor = output.First().AsTensor<float>();
            int height = tensor.Dimensions[^2], width = tensor.Dimensions[^1];
            var prediction = tensor is DenseTensor<float> dense ? dense.Buffer.Span[..(width * height)] :
                tensor.Take(width * height).ToArray().AsSpan();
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

    private static List<Rect> FindRegions(Mask mask, int sourceWidth, int sourceHeight, CancellationToken token)
    {
        var regions = new List<Rect>();
        var queue = new Queue<int>();
        var data = mask.Pixels;
        double sx = (double)sourceWidth / mask.Width, sy = (double)sourceHeight / mask.Height;
        for (int i = 0; i < data.Length; i++)
        {
            if (data[i] < 128) continue;
            token.ThrowIfCancellationRequested();
            data[i] = 0;
            queue.Enqueue(i);
            int left = mask.Width, right = 0, top = mask.Height, bottom = 0;
            while (queue.TryDequeue(out int pixel))
            {
                int x = pixel % mask.Width, y = pixel / mask.Width;
                left = Math.Min(left, x);
                right = Math.Max(right, x);
                top = Math.Min(top, y);
                bottom = Math.Max(bottom, y);
                for (int ny = Math.Max(y - 1, 0); ny <= Math.Min(y + 1, mask.Height - 1); ny++)
                for (int nx = Math.Max(x - 1, 0); nx <= Math.Min(x + 1, mask.Width - 1); nx++)
                {
                    int neighbor = ny * mask.Width + nx;
                    if (data[neighbor] < 128) continue;
                    data[neighbor] = 0;
                    queue.Enqueue(neighbor);
                }
            }
            regions.Add(new Rect(left * sx, top * sy, (right - left + 1) * sx, (bottom - top + 1) * sy));
        }
        return regions;
    }
}
