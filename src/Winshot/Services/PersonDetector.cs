using Microsoft.ML.OnnxRuntime;
using Microsoft.ML.OnnxRuntime.Tensors;

namespace Winshot;

/// <summary>
/// People in an image, for Auto-Redact (macshot uses Vision's VNDetectHumanRectanglesRequest). Windows has no
/// person detector, so this runs YOLOX-S, a COCO object detector, and keeps its "person" class.
/// </summary>
public static class PersonDetector
{
    internal const int InputSize = 640;
    internal const int OutputColumns = 85; // cx, cy, w, h, objectness, 80 COCO class scores
    private const int PersonClass = 0;
    // People in photos inside a screenshot are small after scaling to 640 and score 0.3 or less; UI never
    // scored above 0.05 in macshot's screenshots. Redaction would rather cover too much than miss someone.
    private const float ScoreThreshold = 0.2f;
    private const float OverlapThreshold = 0.45f;
    private const byte PaddingValue = 114;
    private static readonly int[] Strides = [8, 16, 32];
    private static readonly string ModelPath = Path.Combine(AppPaths.InstallDirectory, "Resources", "Models", "yolox_s.onnx");
    private static readonly Lazy<InferenceSession> Session = new(() => new InferenceSession(ModelPath));
    private static readonly SemaphoreSlim InferenceGate = new(1, 1);

    public static bool IsAvailable => File.Exists(ModelPath);

    /// <summary>Each person's bounding box in top-left source pixel coordinates.</summary>
    public static async Task<IReadOnlyList<Rect>> DetectPeopleAsync(BitmapSource image,
        CancellationToken cancellationToken = default)
    {
        if (!IsAvailable || image.PixelWidth < 1 || image.PixelHeight < 1) return [];
        if (!image.IsFrozen) image = (BitmapSource)image.GetCurrentValueAsFrozen();
        await InferenceGate.WaitAsync(cancellationToken).ConfigureAwait(false);
        try { return await Task.Run(() => Detect(image, cancellationToken), cancellationToken).ConfigureAwait(false); }
        finally { InferenceGate.Release(); }
    }

    private static IReadOnlyList<Rect> Detect(BitmapSource image, CancellationToken token)
    {
        try
        {
            // YOLOX preprocessing: scale to fit 640×640 keeping the aspect ratio, top-left aligned,
            // padded with 114, BGR planes with 0–255 values.
            double scale = Math.Min((double)InputSize / image.PixelWidth, (double)InputSize / image.PixelHeight);
            int width = Math.Clamp((int)(image.PixelWidth * scale), 1, InputSize);
            int height = Math.Clamp((int)(image.PixelHeight * scale), 1, InputSize);
            var resized = BitmapUtil.Resize(image, width, height);
            var pixels = BitmapUtil.GetBgraPixels(resized, out int stride);
            int area = InputSize * InputSize;
            var input = new DenseTensor<float>([1, 3, InputSize, InputSize]);
            var values = input.Buffer.Span;
            values.Fill(PaddingValue);
            for (int y = 0; y < height; y++)
            {
                for (int x = 0; x < width; x++)
                {
                    int source = y * stride + x * 4, target = y * InputSize + x;
                    values[target] = pixels[source];
                    values[area + target] = pixels[source + 1];
                    values[2 * area + target] = pixels[source + 2];
                }
            }
            token.ThrowIfCancellationRequested();
            var session = Session.Value;
            var inputName = session.InputMetadata.Keys.First();
            var outputName = session.OutputMetadata.Keys.First();
            using var output = session.Run([NamedOnnxValue.CreateFromTensor(inputName, input)], [outputName]);
            token.ThrowIfCancellationRequested();
            var tensor = output.First().AsTensor<float>();
            if (tensor.Dimensions.Length != 3 || tensor.Dimensions[2] != OutputColumns) return [];
            var prediction = tensor is DenseTensor<float> dense ? dense.Buffer.Span : tensor.ToArray().AsSpan();
            return PeopleFromOutput(prediction, scale, image.PixelWidth, image.PixelHeight);
        }
        catch (Exception error) when (!token.IsCancellationRequested)
        {
            Log.Debug($"Person detection failed: {error.GetType().Name}");
            return [];
        }
    }

    /// <summary>Decodes YOLOX's raw grid output for a 640×640 input into person boxes in source pixels.</summary>
    internal static IReadOnlyList<Rect> PeopleFromOutput(ReadOnlySpan<float> output, double scale, int imageWidth, int imageHeight)
    {
        var candidates = new List<(Rect Box, float Score)>();
        int row = 0;
        foreach (int stride in Strides)
        {
            int cells = InputSize / stride;
            for (int gridY = 0; gridY < cells; gridY++)
            for (int gridX = 0; gridX < cells; gridX++, row++)
            {
                int offset = row * OutputColumns;
                if (offset + OutputColumns > output.Length) return [];
                float score = output[offset + 4] * output[offset + 5 + PersonClass];
                if (!(score >= ScoreThreshold)) continue;
                double centerX = (output[offset] + gridX) * stride, centerY = (output[offset + 1] + gridY) * stride;
                double width = Math.Exp(output[offset + 2]) * stride, height = Math.Exp(output[offset + 3]) * stride;
                double left = Math.Clamp((centerX - width / 2) / scale, 0, imageWidth);
                double top = Math.Clamp((centerY - height / 2) / scale, 0, imageHeight);
                double right = Math.Clamp((centerX + width / 2) / scale, 0, imageWidth);
                double bottom = Math.Clamp((centerY + height / 2) / scale, 0, imageHeight);
                if (right - left < 1 || bottom - top < 1 || !double.IsFinite(right) || !double.IsFinite(bottom)) continue;
                candidates.Add((new Rect(left, top, right - left, bottom - top), score));
            }
        }

        var people = new List<Rect>();
        foreach (var (box, _) in candidates.OrderByDescending(candidate => candidate.Score))
        {
            if (people.Any(kept => Overlap(kept, box) > OverlapThreshold)) continue;
            people.Add(box);
        }
        return people;
    }

    private static double Overlap(Rect a, Rect b)
    {
        var intersection = Rect.Intersect(a, b);
        if (intersection.IsEmpty) return 0;
        double shared = intersection.Width * intersection.Height;
        return shared / (a.Width * a.Height + b.Width * b.Height - shared);
    }
}
