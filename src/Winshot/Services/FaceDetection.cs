using Microsoft.ML.OnnxRuntime;
using Microsoft.ML.OnnxRuntime.Tensors;
using Windows.Graphics.Imaging;
using Windows.Media.FaceAnalysis;

namespace Winshot;

/// <summary>
/// Faces in an image, for Auto-Redact (macshot uses Vision's VNDetectFaceRectanglesRequest). Windows' FaceDetector
/// misses small and turned faces, so this runs YuNet, a small face detector, and uses FaceDetector only when the
/// model is absent.
/// </summary>
public static class FaceDetection
{
    // YuNet finds faces of about 10 to 300 pixels. Larger faces are found in halved copies of the image, down to a
    // copy no larger than a face it finds well. Large images are searched in tiles that overlap by more than the
    // largest face, so memory stays bounded and every face lies whole in one tile.
    internal const int TileSize = 1024;
    internal const int TileOverlap = 320;
    private const int SmallestLevel = 160;
    private const int Divisor = 32;
    // Clear faces score above 0.85. Small and partly hidden faces in crowds score from about 0.7, where hands and the
    // backs of heads begin; redaction would rather cover a few of those than miss a face.
    private const float ScoreThreshold = 0.7f;
    private const float OverlapThreshold = 0.3f;
    private const float ContainedThreshold = 0.6f;
    private static readonly int[] Strides = [8, 16, 32];
    private static readonly string ModelPath =
        Path.Combine(AppPaths.InstallDirectory, "Resources", "Models", "face_detection_yunet_2026may.onnx");
    private static readonly Lazy<InferenceSession> Session = new(() => new InferenceSession(ModelPath));
    private static readonly SemaphoreSlim InferenceGate = new(1, 1);

    public static bool IsAvailable => File.Exists(ModelPath);

    /// <summary>Each face's bounding box in top-left source pixel coordinates.</summary>
    public static async Task<IReadOnlyList<Rect>> DetectFacesAsync(BitmapSource image, CancellationToken cancellationToken = default)
    {
        if (image.PixelWidth < 1 || image.PixelHeight < 1) return [];
        if (!image.IsFrozen) image = (BitmapSource)image.GetCurrentValueAsFrozen();
        if (!IsAvailable) return await DetectWithWindowsAsync(image, cancellationToken).ConfigureAwait(false);
        await InferenceGate.WaitAsync(cancellationToken).ConfigureAwait(false);
        try { return await Task.Run(() => Detect(image, cancellationToken), cancellationToken).ConfigureAwait(false); }
        finally { InferenceGate.Release(); }
    }

    private static IReadOnlyList<Rect> Detect(BitmapSource image, CancellationToken token)
    {
        try
        {
            var session = Session.Value;
            var inputName = session.InputMetadata.Keys.First();
            var candidates = new List<(Rect Box, float Score)>();
            for (double scale = 1; ; scale /= 2)
            {
                int width = Math.Max(1, (int)Math.Round(image.PixelWidth * scale));
                int height = Math.Max(1, (int)Math.Round(image.PixelHeight * scale));
                BitmapSource level = scale == 1 ? image : BitmapUtil.Resize(image, width, height);
                if (level.Format != PixelFormats.Bgra32) level = new FormatConvertedBitmap(level, PixelFormats.Bgra32, null, 0);
                foreach (int top in TileStarts(height))
                foreach (int left in TileStarts(width))
                {
                    token.ThrowIfCancellationRequested();
                    var tile = new Int32Rect(left, top, Math.Min(TileSize, width - left), Math.Min(TileSize, height - top));
                    foreach (var (box, score) in DetectTile(session, inputName, level, tile))
                        candidates.Add((new Rect((box.X + left) / scale, (box.Y + top) / scale, box.Width / scale, box.Height / scale), score));
                }
                if (Math.Max(width, height) <= SmallestLevel) break;
            }
            var bounds = new Rect(0, 0, image.PixelWidth, image.PixelHeight);
            return Suppress(candidates).Select(box => Rect.Intersect(box, bounds)).Where(box => !box.IsEmpty).ToArray();
        }
        catch (Exception error) when (!token.IsCancellationRequested)
        {
            Log.Debug($"Face detection failed: {error.GetType().Name}");
            return [];
        }
    }

    /// <summary>Where tiles of <see cref="TileSize"/> start along one side, overlapping by <see cref="TileOverlap"/>.</summary>
    internal static IEnumerable<int> TileStarts(int length)
    {
        if (length <= TileSize) { yield return 0; yield break; }
        int step = TileSize - TileOverlap;
        for (int start = 0; ; start += step)
        {
            if (start + TileSize >= length) { yield return length - TileSize; yield break; }
            yield return start;
        }
    }

    private static List<(Rect Box, float Score)> DetectTile(InferenceSession session, string inputName, BitmapSource level, Int32Rect tile)
    {
        // OpenCV's FaceDetectorYN input: BGR planes with 0–255 values, zero-padded right and down to a multiple of 32.
        int width = (tile.Width + Divisor - 1) / Divisor * Divisor, height = (tile.Height + Divisor - 1) / Divisor * Divisor;
        int stride = tile.Width * 4, area = width * height;
        var pixels = new byte[stride * tile.Height];
        level.CopyPixels(tile, pixels, stride, 0);
        var input = new DenseTensor<float>([1, 3, height, width]);
        var values = input.Buffer.Span;
        for (int y = 0; y < tile.Height; y++)
        {
            for (int x = 0; x < tile.Width; x++)
            {
                int source = y * stride + x * 4, target = y * width + x;
                int alpha = pixels[source + 3];
                for (int channel = 0; channel < 3; channel++)
                {
                    int value = pixels[source + channel];
                    // Transparent pixels show the editor's white canvas, as for OCR.
                    if (alpha != 255) value = 255 - ((255 - value) * alpha + 127) / 255;
                    values[channel * area + target] = value;
                }
            }
        }
        using var outputs = session.Run([NamedOnnxValue.CreateFromTensor(inputName, input)]);
        float[] Output(string name) => outputs.First(output => output.Name == name).AsTensor<float>().ToArray();
        var faces = new List<(Rect Box, float Score)>();
        foreach (int scale in Strides)
            faces.AddRange(FacesFromOutput(scale, width / scale, height / scale,
                Output($"cls_{scale}"), Output($"obj_{scale}"), Output($"bbox_{scale}")));
        return faces;
    }

    /// <summary>Decodes one YuNet stride's grid into confident face boxes in input pixels (OpenCV's FaceDetectorYN).</summary>
    internal static IEnumerable<(Rect Box, float Score)> FacesFromOutput(int stride, int columns, int rows,
        float[] classScores, float[] objectness, float[] boxes)
    {
        int cells = columns * rows;
        if (classScores.Length < cells || objectness.Length < cells || boxes.Length < cells * 4) yield break;
        for (int row = 0; row < rows; row++)
        for (int column = 0; column < columns; column++)
        {
            int index = row * columns + column;
            float score = MathF.Sqrt(Math.Clamp(classScores[index], 0, 1) * Math.Clamp(objectness[index], 0, 1));
            if (!(score >= ScoreThreshold)) continue;
            double centerX = (column + boxes[index * 4]) * stride, centerY = (row + boxes[index * 4 + 1]) * stride;
            double width = Math.Exp(boxes[index * 4 + 2]) * stride, height = Math.Exp(boxes[index * 4 + 3]) * stride;
            if (!double.IsFinite(width) || !double.IsFinite(height) || width < 1 || height < 1) continue;
            yield return (new Rect(centerX - width / 2, centerY - height / 2, width, height), score);
        }
    }

    /// <summary>
    /// Keeps the most confident box of each face: one found again at another size, by a neighbouring grid cell, or
    /// cut off at a tile's edge overlaps it or lies mostly inside it.
    /// </summary>
    internal static IReadOnlyList<Rect> Suppress(IEnumerable<(Rect Box, float Score)> candidates)
    {
        var faces = new List<Rect>();
        foreach (var (box, _) in candidates.OrderByDescending(candidate => candidate.Score))
        {
            if (faces.Any(kept => Overlaps(kept, box))) continue;
            faces.Add(box);
        }
        return faces;
    }

    private static bool Overlaps(Rect a, Rect b)
    {
        var intersection = Rect.Intersect(a, b);
        if (intersection.IsEmpty) return false;
        double shared = intersection.Width * intersection.Height, areaA = a.Width * a.Height, areaB = b.Width * b.Height;
        return shared / (areaA + areaB - shared) > OverlapThreshold || shared / Math.Min(areaA, areaB) > ContainedThreshold;
    }

    private static Task<IReadOnlyList<Rect>> DetectWithWindowsAsync(BitmapSource image, CancellationToken cancellationToken) =>
        Task.Run<IReadOnlyList<Rect>>(async () =>
        {
            if (!FaceDetector.IsSupported) return [];
            var format = FaceDetector.IsBitmapPixelFormatSupported(BitmapPixelFormat.Gray8) ? BitmapPixelFormat.Gray8 :
                FaceDetector.GetSupportedBitmapPixelFormats().FirstOrDefault();
            if (format == BitmapPixelFormat.Unknown) return [];
            using var bgra = VisionOCR.CreateSoftwareBitmap(image);
            using var supported = SoftwareBitmap.Convert(bgra, format);
            var detector = await FaceDetector.CreateAsync().AsTask(cancellationToken).ConfigureAwait(false);
            var faces = await detector.DetectFacesAsync(supported).AsTask(cancellationToken).ConfigureAwait(false);
            return faces.Select(face => face.FaceBox).Select(box => new Rect(box.X, box.Y, box.Width, box.Height)).ToArray();
        }, cancellationToken);
}
