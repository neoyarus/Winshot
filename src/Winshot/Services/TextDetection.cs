using Microsoft.ML.OnnxRuntime;
using Microsoft.ML.OnnxRuntime.Tensors;

namespace Winshot;

/// <summary>
/// Where text is in an image, for Auto-Redact (macshot boxes the lines Vision's text recognition reads). Windows OCR
/// drops short words ("EN", "3", "10%"), light text on colour and words at the start of a line, and its word boxes
/// often start a letter or two late, so this runs PaddleOCR's PP-OCRv5 mobile text detector (a DBNet). It finds text
/// without reading it, so it can't tell an icon from a one-letter word and boxes some icons too.
/// </summary>
public static class TextDetection
{
    // DBNet outputs each pixel's chance of being text. Pixels above 0.3 form regions, a region whose pixels average at
    // least 0.5 is text, and its box grows by its area × 1.6 / perimeter to cover whole letters (PaddleOCR's settings).
    private const float PixelThreshold = 0.3f, BoxThreshold = 0.5f;
    private const double Unclip = 1.6;
    private const int MinSide = 3;
    // Larger images are searched in tiles; lines cut by a tile edge are joined again. On a GPU every tile is padded
    // to one of the face search's sizes, which are built ahead of time.
    internal const int MaxTile = 1920, TileOverlap = 96;
    internal static readonly string ModelPath = Path.Combine(AppPaths.InstallDirectory, "Resources", "Models", "ppocr_v5_mobile_det.onnx");
    private static readonly DeviceSession Session = new(ModelPath, InferenceWork.Text, varyingSizes: true);
    private static readonly SemaphoreSlim InferenceGate = new(1, 1);
    private static int prepared;

    public static bool IsAvailable => File.Exists(ModelPath);

    /// <summary>Each text region's box in top-left source pixels, or null when the model is absent or failed, so the
    /// caller can fall back to OCR.</summary>
    public static async Task<IReadOnlyList<Rect>?> DetectTextAsync(BitmapSource image, CancellationToken cancellationToken = default)
    {
        if (!IsAvailable || image.PixelWidth < 1 || image.PixelHeight < 1) return null;
        if (!image.IsFrozen) image = (BitmapSource)image.GetCurrentValueAsFrozen();
        await InferenceGate.WaitAsync(cancellationToken).ConfigureAwait(false);
        try { return await Task.Run(() => Detect(image, cancellationToken), cancellationToken).ConfigureAwait(false); }
        catch (Exception error) when (error is not OperationCanceledException)
        {
            Log.Debug($"Text detection failed: {error.GetType().Name}: {error.Message}");
            return null;
        }
        finally { InferenceGate.Release(); }
    }

    /// <summary>Loads the model on its device and runs it once at the sizes it will meet, in the background.</summary>
    public static void Prepare()
    {
        if (!IsAvailable) return;
        InferenceDevices.ModelsUsed();
        if (Interlocked.Exchange(ref prepared, 1) == 1) return;
        _ = Task.Run(async () =>
        {
            await InferenceGate.WaitAsync().ConfigureAwait(false);
            try
            {
                var sizes = InferenceDevices.For(InferenceWork.Text).IsGpu
                    ? new[] { (FaceDetection.GpuTileWidth, FaceDetection.GpuTileHeight), (FaceDetection.GpuSmallTileWidth, FaceDetection.GpuSmallTileHeight) }
                    : [(64, 64)];
                foreach (var (width, height) in sizes)
                    Probability(new DenseTensor<float>([1, 3, height, width]), width, height);
            }
            catch (Exception error) { Log.Debug($"Preparing text detection failed: {error.GetType().Name}"); }
            finally
            {
                InferenceDevices.ModelsUsed();
                InferenceGate.Release();
            }
        });
    }

    /// <summary>Prepares again on a newly chosen device, if the model was prepared before.</summary>
    internal static void DeviceChanged()
    {
        if (Interlocked.Exchange(ref prepared, 0) == 1) Prepare();
    }

    /// <summary>Unloads the model; the next search or <see cref="Prepare"/> loads it again.</summary>
    internal static async Task<bool> ReleaseAsync(bool ifIdle = false)
    {
        await InferenceGate.WaitAsync().ConfigureAwait(false);
        try
        {
            if (!Session.Release(ifIdle)) return false;
            Volatile.Write(ref prepared, 0);
            return true;
        }
        finally { InferenceGate.Release(); }
    }

    private static IReadOnlyList<Rect> Detect(BitmapSource image, CancellationToken token)
    {
        bool fixedSizes = InferenceDevices.For(InferenceWork.Text).IsGpu;
        int tileWidth = fixedSizes ? FaceDetection.GpuTileWidth : MaxTile;
        int tileHeight = fixedSizes ? FaceDetection.GpuTileHeight : MaxTile;
        var boxes = new List<Rect>();
        var rows = FaceDetection.TileSpans(image.PixelHeight, tileHeight, TileOverlap);
        var columns = FaceDetection.TileSpans(image.PixelWidth, tileWidth, TileOverlap);
        foreach (var (top, height) in rows)
        foreach (var (left, width) in columns)
        {
            token.ThrowIfCancellationRequested();
            var (inputWidth, inputHeight) = InputFor(width, height, fixedSizes);
            var input = new DenseTensor<float>([1, 3, inputHeight, inputWidth]);
            // BGR planes scaled to −1…1; the padding right and below stays 0 (mid grey).
            FaceDetection.Region.Read(image, new Int32Rect(left, top, width, height))
                .Sample(left, top, 1, width, height, input.Buffer, inputWidth, inputHeight, subtractMean: false);
            Normalize(input.Buffer.Span, inputWidth, inputHeight, width, height);
            var probability = Probability(input, inputWidth, inputHeight);
            foreach (var box in Regions(probability, inputWidth, width, height))
                boxes.Add(new Rect(box.X + left, box.Y + top, box.Width, box.Height));
        }
        return rows.Count * columns.Count > 1 ? JoinCutLines(boxes) : boxes;
    }

    /// <summary>The input a tile goes into: on a GPU the smallest prepared size that holds it; on the CPU the tile
    /// rounded up to DBNet's multiple of 32.</summary>
    internal static (int Width, int Height) InputFor(int width, int height, bool fixedSizes) =>
        !fixedSizes ? (Math.Max(32, (width + 31) / 32 * 32), Math.Max(32, (height + 31) / 32 * 32)) :
        width <= FaceDetection.GpuSmallTileWidth && height <= FaceDetection.GpuSmallTileHeight
            ? (FaceDetection.GpuSmallTileWidth, FaceDetection.GpuSmallTileHeight)
            : (FaceDetection.GpuTileWidth, FaceDetection.GpuTileHeight);

    private static void Normalize(Span<float> planes, int planeWidth, int planeHeight, int width, int height)
    {
        int area = planeWidth * planeHeight;
        for (int channel = 0; channel < 3; channel++)
        for (int y = 0; y < height; y++)
        {
            var row = planes.Slice(channel * area + y * planeWidth, width);
            for (int x = 0; x < row.Length; x++) row[x] = row[x] / 127.5f - 1;
        }
    }

    private static float[] Probability(DenseTensor<float> input, int width, int height) => Session.Run(session =>
    {
        using var outputs = session.Run([NamedOnnxValue.CreateFromTensor(session.InputMetadata.Keys.First(), input)]);
        var tensor = outputs.First().AsTensor<float>();
        var values = tensor is DenseTensor<float> dense ? dense.Buffer.Span : tensor.ToArray();
        if (values.Length < width * height) throw new InvalidOperationException("The text map has the wrong size.");
        return values[..(width * height)].ToArray();
    });

    /// <summary>
    /// Text boxes in a probability map <paramref name="stride"/> values wide, of which the top-left
    /// <paramref name="width"/>×<paramref name="height"/> is image: PaddleOCR's DBNet post-processing for upright text.
    /// Pixels above the threshold, grown one pixel right and down, form 8-connected regions; a region averaging at
    /// least the box threshold becomes its bounding box grown by area × 1.6 / perimeter, clipped to the image.
    /// </summary>
    internal static List<Rect> Regions(ReadOnlySpan<float> probability, int stride, int width, int height)
    {
        int count = width * height;
        var on = new bool[count];
        for (int y = 0; y < height; y++)
        for (int x = 0; x < width; x++)
        {
            int p = y * stride + x;
            on[y * width + x] = probability[p] > PixelThreshold ||
                x > 0 && probability[p - 1] > PixelThreshold ||
                y > 0 && probability[p - stride] > PixelThreshold ||
                x > 0 && y > 0 && probability[p - stride - 1] > PixelThreshold;
        }

        // Two-pass labelling with union-find over the four neighbours already visited.
        var labels = new int[count];
        var parent = new List<int> { 0 };
        int Find(int label)
        {
            while (parent[label] != label) label = parent[label] = parent[parent[label]];
            return label;
        }
        void Union(int a, int b)
        {
            a = Find(a); b = Find(b);
            if (a != b) parent[Math.Max(a, b)] = Math.Min(a, b);
        }
        for (int y = 0; y < height; y++)
        for (int x = 0; x < width; x++)
        {
            int i = y * width + x;
            if (!on[i]) continue;
            int label = 0;
            void Join(int neighbour)
            {
                if (neighbour == 0) return;
                if (label == 0) label = neighbour;
                else Union(label, neighbour);
            }
            if (x > 0) Join(labels[i - 1]);
            if (y > 0)
            {
                if (x > 0) Join(labels[i - width - 1]);
                Join(labels[i - width]);
                if (x + 1 < width) Join(labels[i - width + 1]);
            }
            if (label == 0)
            {
                label = parent.Count;
                parent.Add(label);
            }
            labels[i] = label;
        }

        int labelCount = parent.Count;
        var lefts = new int[labelCount];
        var tops = new int[labelCount];
        var rights = new int[labelCount];
        var bottoms = new int[labelCount];
        var pixelCounts = new int[labelCount];
        var sums = new double[labelCount];
        for (int y = 0; y < height; y++)
        for (int x = 0; x < width; x++)
        {
            int i = y * width + x;
            if (labels[i] == 0) continue;
            int root = Find(labels[i]);
            if (pixelCounts[root]++ == 0)
            {
                (lefts[root], tops[root], rights[root], bottoms[root]) = (x, y, x, y);
            }
            else
            {
                lefts[root] = Math.Min(lefts[root], x);
                rights[root] = Math.Max(rights[root], x);
                bottoms[root] = y;
            }
            sums[root] += probability[y * stride + x];
        }

        var boxes = new List<Rect>();
        var image = new Rect(0, 0, width, height);
        for (int root = 1; root < labelCount; root++)
        {
            if (pixelCounts[root] == 0) continue;
            int left = lefts[root], top = tops[root];
            int w = rights[root] - left + 1, h = bottoms[root] - top + 1;
            if (Math.Min(w, h) < MinSide || sums[root] / pixelCounts[root] < BoxThreshold) continue;
            double grow = (double)w * h * Unclip / (2.0 * (w + h));
            var box = Rect.Intersect(new Rect(left - grow, top - grow, w + 2 * grow, h + 2 * grow), image);
            if (!box.IsEmpty) boxes.Add(box);
        }
        return boxes.OrderBy(box => box.Top).ThenBy(box => box.Left).ToList();
    }

    /// <summary>Joins boxes that overlap on one line (a line cut by a tile edge is found in both tiles).</summary>
    internal static List<Rect> JoinCutLines(List<Rect> boxes)
    {
        // Sorted by top, a box can only join the boxes after it that start above its bottom.
        var joined = boxes.OrderBy(box => box.Top).ToList();
        for (int i = 0; i < joined.Count; i++)
        {
            for (int j = i + 1; j < joined.Count && joined[j].Top < joined[i].Bottom; j++)
            {
                var a = joined[i];
                var b = joined[j];
                var shared = Rect.Intersect(a, b);
                if (shared.IsEmpty || shared.Width <= 0 || shared.Height < 0.5 * Math.Min(a.Height, b.Height)) continue;
                a.Union(b);
                joined[i] = a;
                joined.RemoveAt(j);
                j = i;  // the grown box may now reach boxes it skipped
            }
        }
        return joined;
    }

    /// <summary>
    /// OCR lines whose word boxes reach across the detected text they sit in: Windows OCR's word boxes often start a
    /// letter or two late, which left the first letters of a redacted word showing. Each word grows within the text
    /// region it overlaps, up to the neighbouring words, and to the region's height when that is at most twice its own.
    /// </summary>
    internal static IReadOnlyList<OCRTextObservation> FitWords(IReadOnlyList<OCRTextObservation> lines, IReadOnlyList<Rect> regions)
    {
        var fitted = new List<OCRTextObservation>(lines.Count);
        foreach (var line in lines)
        {
            var words = line.Words.ToArray();
            for (int i = 0; i < words.Length; i++)
            {
                var bounds = line.Words[i].Bounds;
                if (bounds.IsEmpty) continue;
                var region = Rect.Empty;
                foreach (var candidate in regions)
                {
                    var shared = Rect.Intersect(candidate, bounds);
                    if (!shared.IsEmpty && shared.Width > 0 && shared.Height >= 0.5 * bounds.Height) region.Union(candidate);
                }
                if (region.IsEmpty) continue;
                double previous = i > 0 && !line.Words[i - 1].Bounds.IsEmpty ? line.Words[i - 1].Bounds.Right : double.NegativeInfinity;
                double next = i + 1 < words.Length && !line.Words[i + 1].Bounds.IsEmpty ? line.Words[i + 1].Bounds.Left : double.PositiveInfinity;
                double left = Math.Min(bounds.Left, Math.Max(region.Left, previous));
                double right = Math.Max(bounds.Right, Math.Min(region.Right, next));
                double top = bounds.Top, bottom = bounds.Bottom;
                if (region.Height <= 2 * bounds.Height)
                {
                    top = Math.Min(top, region.Top);
                    bottom = Math.Max(bottom, region.Bottom);
                }
                words[i] = words[i] with { Bounds = new Rect(left, top, right - left, bottom - top) };
            }
            var box = line.BoundingBox;
            foreach (var word in words) if (!word.Bounds.IsEmpty) box.Union(word.Bounds);
            fitted.Add(new OCRTextObservation(line.Text, box, words));
        }
        return fitted;
    }
}
