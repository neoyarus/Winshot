using Microsoft.ML.OnnxRuntime;
using Microsoft.ML.OnnxRuntime.Tensors;
using Windows.Graphics.Imaging;
using Windows.Media.FaceAnalysis;

namespace Winshot;

/// <summary>
/// Faces in an image, for Auto-Redact (macshot uses Vision's VNDetectFaceRectanglesRequest). Windows' FaceDetector
/// misses small and turned faces, so this runs RetinaFace with a MobileNetV2 backbone, and uses FaceDetector only
/// when the model is absent.
/// </summary>
public static class FaceDetection
{
    // RetinaFace's anchors span 16 to 512 pixels. Larger faces are found in halved copies of the image, down to a
    // copy of at most 640 pixels. Larger images are searched in tiles that overlap by more than the faces a copy is
    // left to find, so memory stays bounded and every face lies whole in one tile.
    internal const int MaxTile = 1920;
    internal const int TileOverlap = 400;
    private const int SmallestLevel = 640;
    // On WIDER FACE, 96% of the boxes scoring 0.85 or more are faces (most of the rest are blurry or hidden faces
    // the dataset leaves unlabelled), and they cover 81% of its faces 20 pixels or taller. Hands, the backs of heads
    // and faces in patterns score lower.
    private const float ScoreThreshold = 0.85f;
    private const float OverlapThreshold = 0.4f;
    private const float ContainedThreshold = 0.6f;
    // RetinaFace's priors (stride, anchor sizes), box variances and BGR channel means.
    private static readonly (int Stride, int[] Sizes)[] Anchors = [(8, [16, 32]), (16, [64, 128]), (32, [256, 512])];
    private const double CenterVariance = 0.1, SizeVariance = 0.2;
    private static readonly float[] Mean = [104, 117, 123];
    private static readonly string ModelPath = Path.Combine(AppPaths.InstallDirectory, "Resources", "Models", "retinaface_mv2.onnx");
    private static readonly Lazy<InferenceSession> Session = new(() =>
    {
        // Every image has its own size; without the arena each run's memory is returned rather than kept.
        using var options = new SessionOptions { EnableCpuMemArena = false };
        return new InferenceSession(ModelPath, options);
    });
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
                foreach (var (top, tileHeight) in TileSpans(height))
                foreach (var (left, tileWidth) in TileSpans(width))
                {
                    token.ThrowIfCancellationRequested();
                    var tile = new Int32Rect(left, top, tileWidth, tileHeight);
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

    /// <summary>Evenly spaced tiles of at most <see cref="MaxTile"/> along one side, overlapping by at least
    /// <see cref="TileOverlap"/>.</summary>
    internal static IReadOnlyList<(int Start, int Length)> TileSpans(int length)
    {
        if (length <= MaxTile) return [(0, length)];
        int count = (length - TileOverlap + MaxTile - TileOverlap - 1) / (MaxTile - TileOverlap);
        int size = (length + (count - 1) * TileOverlap + count - 1) / count;
        return Enumerable.Range(0, count).Select(k => (k * (length - size) / (count - 1), size)).ToArray();
    }

    private static List<(Rect Box, float Score)> DetectTile(InferenceSession session, string inputName, BitmapSource level, Int32Rect tile)
    {
        // RetinaFace's input: BGR planes minus the channel means, at any size.
        int width = tile.Width, height = tile.Height, stride = width * 4, area = width * height;
        var pixels = new byte[stride * height];
        level.CopyPixels(tile, pixels, stride, 0);
        var input = new DenseTensor<float>([1, 3, height, width]);
        var values = input.Buffer.Span;
        for (int y = 0; y < height; y++)
        {
            for (int x = 0; x < width; x++)
            {
                int source = y * stride + x * 4, target = y * width + x;
                int alpha = pixels[source + 3];
                for (int channel = 0; channel < 3; channel++)
                {
                    int value = pixels[source + channel];
                    // Transparent pixels show the editor's white canvas, as for OCR.
                    if (alpha != 255) value = 255 - ((255 - value) * alpha + 127) / 255;
                    values[channel * area + target] = value - Mean[channel];
                }
            }
        }
        using var outputs = session.Run([NamedOnnxValue.CreateFromTensor(inputName, input)]);
        static ReadOnlySpan<float> Values(DisposableNamedOnnxValue output) =>
            output.AsTensor<float>() is DenseTensor<float> dense ? dense.Buffer.Span : output.AsTensor<float>().ToArray();
        return FacesFromOutput(width, height, Values(outputs.First(output => output.Name == "loc")),
            Values(outputs.First(output => output.Name == "conf")));
    }

    /// <summary>Decodes RetinaFace's per-prior box offsets and (background, face) scores for a
    /// <paramref name="width"/>×<paramref name="height"/> input into confident face boxes in input pixels.</summary>
    internal static List<(Rect Box, float Score)> FacesFromOutput(int width, int height, ReadOnlySpan<float> boxes, ReadOnlySpan<float> scores)
    {
        int priors = Anchors.Sum(anchor => anchor.Sizes.Length * ((width + anchor.Stride - 1) / anchor.Stride) *
            ((height + anchor.Stride - 1) / anchor.Stride));
        if (boxes.Length != priors * 4 || scores.Length != priors * 2)
        {
            Log.Debug($"Face detection: {scores.Length / 2} predictions for a {width}×{height} input, expected {priors}");
            return [];
        }
        var faces = new List<(Rect Box, float Score)>();
        int index = 0;
        foreach (var (stride, sizes) in Anchors)
        {
            int rows = (height + stride - 1) / stride, columns = (width + stride - 1) / stride;
            for (int row = 0; row < rows; row++)
            for (int column = 0; column < columns; column++)
            foreach (int size in sizes)
            {
                int prior = index++;
                float score = scores[prior * 2 + 1];
                if (!(score >= ScoreThreshold)) continue;
                double centerX = (column + 0.5) * stride + boxes[prior * 4] * CenterVariance * size;
                double centerY = (row + 0.5) * stride + boxes[prior * 4 + 1] * CenterVariance * size;
                double boxWidth = size * Math.Exp(boxes[prior * 4 + 2] * SizeVariance);
                double boxHeight = size * Math.Exp(boxes[prior * 4 + 3] * SizeVariance);
                if (!double.IsFinite(centerX) || !double.IsFinite(centerY) || !double.IsFinite(boxWidth) ||
                    !double.IsFinite(boxHeight) || boxWidth < 1 || boxHeight < 1) continue;
                faces.Add((new Rect(centerX - boxWidth / 2, centerY - boxHeight / 2, boxWidth, boxHeight), score));
            }
        }
        return faces;
    }

    /// <summary>
    /// Keeps the most confident box of each face: one found again at another size, by a neighbouring prior, or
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
