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
    // Faces below the smallest anchor, like those in chat avatars (4 to 16 pixels), are proposed by YuNet, which is
    // built for small faces, in a copy at twice the size, and each proposal is confirmed by RetinaFace on a crop
    // three times its size, enlarged until the face is about 48 pixels. Clear avatars score 0.99 there; YuNet found
    // every 20 px avatar of a test sheet where RetinaFace's own small model missed 40%. Small boxes need 0.9: most
    // small boxes between 0.85 and 0.9 on WIDER FACE were ears, hands or crowd textures.
    internal const int SmallFace = 32;
    private const float SmallFaceThreshold = 0.9f;
    private const float ProposalThreshold = 0.2f;
    private const int ProposalTile = 960, ProposalOverlap = 64, ProposalLimit = 300;
    internal const int CropSize = 144;
    private const int CropBatch = 64;
    // A GPU builds its work for each input size it meets, which can take a second, so there every input is padded to
    // a size built ahead of time: screen-shaped tiles, and quarter-size ones for halved copies and small selections,
    // for RetinaFace and, at twice the size, for YuNet; and batches of 16 crops. The CPU takes each tile at its own
    // size, which costs it least.
    internal const int GpuTileWidth = 1920, GpuTileHeight = 1088, GpuSmallTileWidth = 960, GpuSmallTileHeight = 544;
    internal const int GpuCropBatch = 16;
    private const float OverlapThreshold = 0.4f;
    private const float ContainedThreshold = 0.6f;
    // RetinaFace's priors (stride, anchor sizes), box variances and BGR channel means.
    private static readonly (int Stride, int[] Sizes)[] Anchors = [(8, [16, 32]), (16, [64, 128]), (32, [256, 512])];
    private const double CenterVariance = 0.1, SizeVariance = 0.2;
    private static readonly float[] Mean = [104, 117, 123], NoMean = [0, 0, 0];
    private static readonly string ModelDirectory = Path.Combine(AppPaths.InstallDirectory, "Resources", "Models");
    private static readonly string ModelPath = Path.Combine(ModelDirectory, "retinaface_mv2.onnx");
    private static readonly string ProposalModelPath = Path.Combine(ModelDirectory, "yunet_n_dynamic.onnx");
    private static readonly int[] YuNetStrides = [8, 16, 32];
    private static readonly SemaphoreSlim InferenceGate = new(1, 1);
    private static Models? models;
    private static int prepared;

    public static bool IsAvailable => File.Exists(ModelPath);

    /// <summary>Both models on one device, with the input sizes that suit it.</summary>
    private sealed class Models : IDisposable
    {
        public readonly InferenceDevice Device;
        public readonly InferenceSession Main;
        public readonly InferenceSession? Proposer;

        public Models(InferenceDevice device)
        {
            Device = device;
            Main = InferenceDevices.CreateSession(ModelPath, device, varyingSizes: true);
            try
            {
                Proposer = File.Exists(ProposalModelPath)
                    ? InferenceDevices.CreateSession(ProposalModelPath, device, varyingSizes: true) : null;
            }
            catch
            {
                Main.Dispose();
                throw;
            }
        }

        public bool FixedSizes => Device.IsGpu;
        public int MainTileWidth => FixedSizes ? GpuTileWidth : MaxTile;
        public int MainTileHeight => FixedSizes ? GpuTileHeight : MaxTile;
        public int ProposalTileWidth => FixedSizes ? GpuTileWidth : ProposalTile;
        public int ProposalTileHeight => FixedSizes ? GpuTileHeight : ProposalTile;
        public int Batch => FixedSizes ? GpuCropBatch : CropBatch;

        /// <summary>The input a tile goes into: on a GPU the smallest fixed size that holds it, padded; on the CPU
        /// the tile's own size.</summary>
        public (int Width, int Height) InputFor(int tileWidth, int tileHeight) =>
            !FixedSizes ? (tileWidth, tileHeight) :
            tileWidth <= GpuSmallTileWidth && tileHeight <= GpuSmallTileHeight ? (GpuSmallTileWidth, GpuSmallTileHeight) :
            (GpuTileWidth, GpuTileHeight);

        /// <summary>Runs each model once at the sizes it will meet, so a GPU builds that work now.</summary>
        public void Warm()
        {
            if (FixedSizes)
            {
                foreach (var (width, height) in new[] { (GpuTileWidth, GpuTileHeight), (GpuSmallTileWidth, GpuSmallTileHeight) })
                {
                    Run(Main, new DenseTensor<float>([1, 3, height, width]), 1, width, height, ScoreThreshold);
                    if (Proposer != null) RunYuNet(Proposer, new DenseTensor<float>([1, 3, 2 * height, 2 * width]), 2 * width, 2 * height);
                }
                Run(Main, new DenseTensor<float>([GpuCropBatch, 3, CropSize, CropSize]), GpuCropBatch, CropSize, CropSize, SmallFaceThreshold);
                return;
            }
            var input = new DenseTensor<float>([1, 3, 64, 64]);
            Run(Main, input, 1, 64, 64, ScoreThreshold);
            if (Proposer != null) RunYuNet(Proposer, input, 64, 64);
        }

        public void Dispose()
        {
            Main.Dispose();
            Proposer?.Dispose();
        }
    }

    /// <summary>The models on <paramref name="device"/>, kept for the next search. Callers hold the gate.</summary>
    private static Models ModelsOn(InferenceDevice device)
    {
        if (models != null && models.Device == device) return models;
        models?.Dispose();
        models = null;
        models = new Models(device);
        return models;
    }

    /// <summary>Loads the models on the current device and runs each once in the background, so the first search
    /// doesn't wait for that. Called when the censor tool's options appear.</summary>
    public static void Prepare()
    {
        if (!IsAvailable) return;
        InferenceDevices.ModelsUsed();
        if (Interlocked.Exchange(ref prepared, 1) == 1) return;
        _ = Task.Run(async () =>
        {
            await InferenceGate.WaitAsync().ConfigureAwait(false);
            try { ModelsOn(InferenceDevices.For(InferenceWork.Faces)).Warm(); }
            catch (Exception error) { Log.Debug($"Preparing face detection failed: {error.GetType().Name}"); }
            finally
            {
                InferenceDevices.ModelsUsed();
                InferenceGate.Release();
            }
        });
    }

    /// <summary>Prepares again on a newly chosen device, if the models were prepared before.</summary>
    internal static void DeviceChanged()
    {
        if (Interlocked.Exchange(ref prepared, 0) == 1) Prepare();
    }

    /// <summary>Unloads the models; the next search or <see cref="Prepare"/> loads them again.</summary>
    internal static async Task<bool> ReleaseAsync(bool ifIdle = false)
    {
        await InferenceGate.WaitAsync().ConfigureAwait(false);
        try
        {
            if (models == null || ifIdle && !InferenceDevices.ModelsIdle) return false;
            models.Dispose();
            models = null;
            Volatile.Write(ref prepared, 0);
            return true;
        }
        finally { InferenceGate.Release(); }
    }

    /// <summary>Each face's bounding box in top-left source pixel coordinates.</summary>
    public static async Task<IReadOnlyList<Rect>> DetectFacesAsync(BitmapSource image, CancellationToken cancellationToken = default)
    {
        if (image.PixelWidth < 1 || image.PixelHeight < 1) return [];
        if (!image.IsFrozen) image = (BitmapSource)image.GetCurrentValueAsFrozen();
        if (!IsAvailable) return await DetectWithWindowsAsync(image, cancellationToken).ConfigureAwait(false);
        await InferenceGate.WaitAsync(cancellationToken).ConfigureAwait(false);
        InferenceDevices.ModelsUsed();
        try { return await Task.Run(() => Detect(image, cancellationToken), cancellationToken).ConfigureAwait(false); }
        finally
        {
            InferenceDevices.ModelsUsed();
            InferenceGate.Release();
        }
    }

    private static IReadOnlyList<Rect> Detect(BitmapSource image, CancellationToken token)
    {
        var device = InferenceDevices.For(InferenceWork.Faces);
        try { return Find(image, ModelsOn(device), token); }
        catch (Exception error) when (device.IsGpu && error is not OperationCanceledException)
        {
            InferenceDevices.GpuFailed(device, error);
            return Detect(image, token);
        }
        catch (Exception error) when (!token.IsCancellationRequested)
        {
            Log.Debug($"Face detection failed: {error.GetType().Name}");
            return [];
        }
    }

    /// <summary>Milliseconds for a face search of a 1920×1080 image on <paramref name="device"/>, after one untimed
    /// search; throws when the device can't run the models.</summary>
    internal static double Benchmark(InferenceDevice device)
    {
        var image = BenchmarkImage();
        InferenceGate.Wait();
        try
        {
            using var trial = new Models(device);
            trial.Warm();
            return InferenceDevices.Timed(() => Find(image, trial, CancellationToken.None));
        }
        finally { InferenceGate.Release(); }
    }

    private static BitmapSource BenchmarkImage()
    {
        const int width = 1920, height = 1080;
        var pixels = new byte[width * height * 4];
        for (int y = 0, i = 0; y < height; y++)
        for (int x = 0; x < width; x++, i += 4)
        {
            pixels[i] = (byte)(x * 255 / width);
            pixels[i + 1] = (byte)(y * 255 / height);
            pixels[i + 2] = (byte)((x ^ y) & 0xFF);
        }
        var image = BitmapSource.Create(width, height, 96, 96, PixelFormats.Bgr32, null, pixels, width * 4);
        image.Freeze();
        return image;
    }

    private static IReadOnlyList<Rect> Find(BitmapSource image, Models models, CancellationToken token)
    {
        var candidates = new List<(Rect Box, float Score)>();
        for (double scale = 1; ; scale /= 2)
        {
            int width = Math.Max(1, (int)Math.Round(image.PixelWidth * scale));
            int height = Math.Max(1, (int)Math.Round(image.PixelHeight * scale));
            var level = scale == 1 ? image : BitmapUtil.Resize(image, width, height);
            foreach (var (top, tileHeight) in TileSpans(height, models.MainTileHeight, TileOverlap))
            foreach (var (left, tileWidth) in TileSpans(width, models.MainTileWidth, TileOverlap))
            {
                token.ThrowIfCancellationRequested();
                // A tile smaller than its input sits at the top left, with the mean colour around it.
                var (inputWidth, inputHeight) = models.InputFor(tileWidth, tileHeight);
                var input = new DenseTensor<float>([1, 3, inputHeight, inputWidth]);
                Region.Read(level, new Int32Rect(left, top, tileWidth, tileHeight))
                    .Sample(left, top, 1, tileWidth, tileHeight, input.Buffer, inputWidth, inputHeight);
                foreach (var (box, score) in Run(models.Main, input, 1, inputWidth, inputHeight, ScoreThreshold)[0])
                    candidates.Add((new Rect((box.X + left) / scale, (box.Y + top) / scale, box.Width / scale, box.Height / scale), score));
            }
            if (Math.Max(width, height) <= SmallestLevel) break;
        }
        if (models.Proposer != null) candidates.AddRange(Confirm(image, models, Propose(image, models, token), token));
        var bounds = new Rect(0, 0, image.PixelWidth, image.PixelHeight);
        return Faces(candidates).Select(box => Rect.Intersect(box, bounds)).Where(box => !box.IsEmpty).ToArray();
    }

    /// <summary>Possible small faces: YuNet's guesses on 2× tiles, most confident first.</summary>
    private static List<Rect> Propose(BitmapSource source, Models models, CancellationToken token)
    {
        var proposals = new List<(Rect Box, float Score)>();
        foreach (var (top, tileHeight) in TileSpans(source.PixelHeight, models.ProposalTileHeight, ProposalOverlap))
        foreach (var (left, tileWidth) in TileSpans(source.PixelWidth, models.ProposalTileWidth, ProposalOverlap))
        {
            token.ThrowIfCancellationRequested();
            // YuNet's input: BGR planes with 0–255 values, zero-padded right and down to a multiple of 32.
            int width = tileWidth * 2, height = tileHeight * 2;
            var (fixedWidth, fixedHeight) = models.InputFor(tileWidth, tileHeight);
            int inputWidth = models.FixedSizes ? 2 * fixedWidth : (width + 31) / 32 * 32;
            int inputHeight = models.FixedSizes ? 2 * fixedHeight : (height + 31) / 32 * 32;
            var input = new DenseTensor<float>([1, 3, inputHeight, inputWidth]);
            Region.Read(source, new Int32Rect(left - 1, top - 1, tileWidth + 2, tileHeight + 2))
                .Sample(left, top, 2, width, height, input.Buffer, inputWidth, inputHeight, subtractMean: false);
            foreach (var (box, score) in RunYuNet(models.Proposer!, input, inputWidth, inputHeight))
                if (Math.Max(box.Width, box.Height) / 2 < SmallFace)
                    proposals.Add((new Rect(left + box.X / 2, top + box.Y / 2, box.Width / 2, box.Height / 2), score));
        }

        return Suppress(proposals).Take(ProposalLimit).ToList();
    }

    /// <summary>The proposals RetinaFace confirms, each on a crop three times its size enlarged until the face is
    /// about 48 pixels.</summary>
    private static List<(Rect Box, float Score)> Confirm(BitmapSource source, Models models, List<Rect> chosen,
        CancellationToken token)
    {
        var confirmed = new List<(Rect Box, float Score)>();
        for (int start = 0; start < chosen.Count; start += models.Batch)
        {
            token.ThrowIfCancellationRequested();
            var batch = chosen.Skip(start).Take(models.Batch).ToList();
            int inputs = models.FixedSizes ? GpuCropBatch : batch.Count;
            var input = new DenseTensor<float>([inputs, 3, CropSize, CropSize]);
            var frames = new (double Left, double Top, double Scale)[batch.Count];
            for (int i = 0; i < batch.Count; i++)
            {
                var proposal = batch[i];
                double side = 3 * Math.Max(4, Math.Max(proposal.Width, proposal.Height));
                double left = proposal.X + proposal.Width / 2 - side / 2, top = proposal.Y + proposal.Height / 2 - side / 2;
                frames[i] = (left, top, CropSize / side);
                int pixels = (int)Math.Ceiling(side) + 3;
                Region.Read(source, new Int32Rect((int)Math.Floor(left) - 1, (int)Math.Floor(top) - 1, pixels, pixels))
                    .Sample(left, top, frames[i].Scale, CropSize, CropSize, input.Buffer.Slice(i * 3 * CropSize * CropSize, 3 * CropSize * CropSize));
            }
            var faces = Run(models.Main, input, inputs, CropSize, CropSize, SmallFaceThreshold);
            for (int i = 0; i < batch.Count; i++)
            {
                var (left, top, scale) = frames[i];
                var proposal = batch[i];
                var found = faces[i]
                    .Select(face => (Box: new Rect(left + face.Box.X / scale, top + face.Box.Y / scale, face.Box.Width / scale, face.Box.Height / scale), face.Score))
                    .Where(face => proposal.Contains(new Point(face.Box.X + face.Box.Width / 2, face.Box.Y + face.Box.Height / 2)))
                    .OrderByDescending(face => face.Score)
                    .Take(1);
                confirmed.AddRange(found);
            }
        }
        return confirmed;
    }

    /// <summary>Runs <paramref name="session"/> on <paramref name="count"/> inputs of one size and decodes each
    /// one's faces at or above <paramref name="threshold"/>.</summary>
    private static List<(Rect Box, float Score)>[] Run(InferenceSession session, DenseTensor<float> input, int count,
        int width, int height, float threshold)
    {
        using var outputs = session.Run([NamedOnnxValue.CreateFromTensor(session.InputMetadata.Keys.First(), input)]);
        var boxes = Values(outputs, "loc");
        var scores = Values(outputs, "conf");
        int boxesEach = boxes.Length / count, scoresEach = scores.Length / count;
        var faces = new List<(Rect Box, float Score)>[count];
        for (int i = 0; i < count; i++)
            faces[i] = FacesFromOutput(width, height, boxes.Slice(i * boxesEach, boxesEach), scores.Slice(i * scoresEach, scoresEach), threshold);
        return faces;
    }

    private static List<(Rect Box, float Score)> RunYuNet(InferenceSession session, DenseTensor<float> input, int width, int height)
    {
        using var outputs = session.Run([NamedOnnxValue.CreateFromTensor(session.InputMetadata.Keys.First(), input)]);
        var faces = new List<(Rect Box, float Score)>();
        foreach (int stride in YuNetStrides)
            faces.AddRange(YuNetFaces(stride, width / stride, height / stride, Values(outputs, $"cls_{stride}"),
                Values(outputs, $"obj_{stride}"), Values(outputs, $"bbox_{stride}"), ProposalThreshold));
        return faces;
    }

    /// <summary>Decodes one YuNet stride's grid into face boxes in input pixels, scored like OpenCV's
    /// FaceDetectorYN.</summary>
    internal static List<(Rect Box, float Score)> YuNetFaces(int stride, int columns, int rows,
        ReadOnlySpan<float> classScores, ReadOnlySpan<float> objectness, ReadOnlySpan<float> boxes, float threshold)
    {
        var faces = new List<(Rect Box, float Score)>();
        int cells = columns * rows;
        if (classScores.Length < cells || objectness.Length < cells || boxes.Length < cells * 4) return faces;
        for (int row = 0; row < rows; row++)
        for (int column = 0; column < columns; column++)
        {
            int index = row * columns + column;
            float score = MathF.Sqrt(Math.Clamp(classScores[index], 0, 1) * Math.Clamp(objectness[index], 0, 1));
            if (!(score >= threshold)) continue;
            double centerX = (column + boxes[index * 4]) * stride, centerY = (row + boxes[index * 4 + 1]) * stride;
            double width = Math.Exp(boxes[index * 4 + 2]) * stride, height = Math.Exp(boxes[index * 4 + 3]) * stride;
            if (!double.IsFinite(width) || !double.IsFinite(height) || width < 1 || height < 1) continue;
            faces.Add((new Rect(centerX - width / 2, centerY - height / 2, width, height), score));
        }
        return faces;
    }

    private static ReadOnlySpan<float> Values(IReadOnlyCollection<DisposableNamedOnnxValue> outputs, string name)
    {
        var tensor = outputs.First(output => output.Name == name).AsTensor<float>();
        return tensor is DenseTensor<float> dense ? dense.Buffer.Span : tensor.ToArray();
    }

    /// <summary>Evenly spaced tiles of at most <paramref name="maxTile"/> along one side, overlapping by at least
    /// <paramref name="overlap"/>.</summary>
    internal static IReadOnlyList<(int Start, int Length)> TileSpans(int length, int maxTile, int overlap)
    {
        if (length <= maxTile) return [(0, length)];
        int count = (length - overlap + maxTile - overlap - 1) / (maxTile - overlap);
        int size = (length + (count - 1) * overlap + count - 1) / count;
        return Enumerable.Range(0, count).Select(k => (k * (length - size) / (count - 1), size)).ToArray();
    }

    /// <summary>A rectangle of an image's pixels, with transparent pixels shown on the editor's white canvas (as for
    /// OCR).</summary>
    internal sealed class Region
    {
        private readonly int left, top, width, height, imageWidth, imageHeight;
        private readonly byte[] pixels;

        private Region(int left, int top, int width, int height, int imageWidth, int imageHeight, byte[] pixels)
        {
            (this.left, this.top, this.width, this.height) = (left, top, width, height);
            (this.imageWidth, this.imageHeight, this.pixels) = (imageWidth, imageHeight, pixels);
        }

        /// <summary>The part of <paramref name="rect"/> inside <paramref name="image"/>. Screenshots (Bgr32) and
        /// rendered copies (Pbgra32) are read as they are; other formats are converted.</summary>
        public static Region Read(BitmapSource image, Int32Rect rect)
        {
            int left = Math.Clamp(rect.X, 0, image.PixelWidth), top = Math.Clamp(rect.Y, 0, image.PixelHeight);
            int right = Math.Clamp(rect.X + rect.Width, left, image.PixelWidth);
            int bottom = Math.Clamp(rect.Y + rect.Height, top, image.PixelHeight);
            int width = right - left, height = bottom - top;
            var pixels = new byte[width * height * 4];
            var format = image.Format;
            var readable = format == PixelFormats.Bgr32 || format == PixelFormats.Bgra32 || format == PixelFormats.Pbgra32
                ? image : new FormatConvertedBitmap(image, PixelFormats.Bgra32, null, 0);
            if (width > 0 && height > 0) readable.CopyPixels(new Int32Rect(left, top, width, height), pixels, width * 4, 0);
            if (format == PixelFormats.Bgr32)
                return new Region(left, top, width, height, image.PixelWidth, image.PixelHeight, pixels);
            if (format == PixelFormats.Pbgra32)
            {
                // Premultiplied over white: colour + (255 − alpha).
                for (int i = 0; i < pixels.Length; i += 4)
                {
                    int transparency = 255 - pixels[i + 3];
                    if (transparency == 0) continue;
                    for (int channel = 0; channel < 3; channel++)
                        pixels[i + channel] = (byte)Math.Min(255, pixels[i + channel] + transparency);
                }
                return new Region(left, top, width, height, image.PixelWidth, image.PixelHeight, pixels);
            }
            return FromBgra(pixels, left, top, width, height, image.PixelWidth, image.PixelHeight);
        }

        /// <summary>A region from straight (not premultiplied) BGRA pixels.</summary>
        internal static Region FromBgra(byte[] pixels, int left, int top, int width, int height, int imageWidth, int imageHeight)
        {
            for (int i = 0; i < pixels.Length; i += 4)
            {
                int alpha = pixels[i + 3];
                if (alpha == 255) continue;
                for (int channel = 0; channel < 3; channel++)
                    pixels[i + channel] = (byte)(255 - ((255 - pixels[i + channel]) * alpha + 127) / 255);
                pixels[i + 3] = 255;
            }
            return new Region(left, top, width, height, imageWidth, imageHeight, pixels);
        }

        /// <summary>
        /// Fills BGR input planes of <paramref name="planeWidth"/>×<paramref name="planeHeight"/> (the output size
        /// when 0) with an <paramref name="outputWidth"/>×<paramref name="outputHeight"/> view at their top left:
        /// output pixel (u, v) shows image point (<paramref name="x0"/> + (u + 0.5) / <paramref name="scale"/> − 0.5,
        /// …), interpolated bilinearly. RetinaFace's input subtracts the channel means, which also shows the mean
        /// colour outside the image; YuNet's keeps 0–255 values and shows black there. The region must hold every
        /// pixel inside the image that the view touches.
        /// </summary>
        public void Sample(double x0, double y0, double scale, int outputWidth, int outputHeight, Memory<float> planes,
            int planeWidth = 0, int planeHeight = 0, bool subtractMean = true)
        {
            if (planeWidth <= 0) planeWidth = outputWidth;
            if (planeHeight <= 0) planeHeight = outputHeight;
            int area = planeWidth * planeHeight;
            var mean = subtractMean ? Mean : NoMean;
            if (scale == 1 && x0 == left && y0 == top && outputWidth == width && outputHeight == height)
            {
                ForEachRow(outputHeight, outputWidth, v =>
                {
                    var target = planes.Span;
                    for (int u = 0, p = v * width * 4; u < outputWidth; u++, p += 4)
                    for (int channel = 0; channel < 3; channel++)
                        target[channel * area + v * planeWidth + u] = pixels[p + channel] - mean[channel];
                });
                return;
            }
            if (width == 0 || height == 0) return;
            // Each output column's two source columns and weights, and likewise for rows. A source pixel outside the
            // image (or the region) gets no weight: zero, once any mean is subtracted.
            var (columns, columnWeights) = Taps(x0, scale, outputWidth, left, width, imageWidth);
            var (rows, rowWeights) = Taps(y0, scale, outputHeight, top, height, imageHeight);
            ForEachRow(outputHeight, outputWidth, v =>
            {
                var target = planes.Span;
                int rowA = rows[2 * v] * width, rowB = rows[2 * v + 1] * width;
                float weightA = rowWeights[2 * v], weightB = rowWeights[2 * v + 1];
                int index = v * planeWidth;
                for (int u = 0; u < outputWidth; u++, index++)
                {
                    int left0 = columns[2 * u], left1 = columns[2 * u + 1];
                    float w00 = weightA * columnWeights[2 * u], w01 = weightA * columnWeights[2 * u + 1];
                    float w10 = weightB * columnWeights[2 * u], w11 = weightB * columnWeights[2 * u + 1];
                    int a = (rowA + left0) * 4, b = (rowA + left1) * 4, c = (rowB + left0) * 4, d = (rowB + left1) * 4;
                    for (int channel = 0; channel < 3; channel++)
                    {
                        float m = mean[channel];
                        target[channel * area + index] = w00 * (pixels[a + channel] - m) + w01 * (pixels[b + channel] - m) +
                                                         w10 * (pixels[c + channel] - m) + w11 * (pixels[d + channel] - m);
                    }
                }
            });
        }

        /// <summary>Runs <paramref name="row"/> for each output row, spread over the cores for large views.</summary>
        private static void ForEachRow(int rows, int width, Action<int> row)
        {
            if ((long)rows * width < 256 * 1024)
                for (int v = 0; v < rows; v++) row(v);
            else
                Parallel.For(0, rows, row);
        }

        /// <summary>For each of <paramref name="count"/> outputs along one axis, the two region pixels it blends
        /// and their weights (zero for pixels outside the image or the region).</summary>
        private static (int[] Indices, float[] Weights) Taps(double origin, double scale, int count, int regionStart,
            int regionLength, int imageLength)
        {
            var indices = new int[2 * count];
            var weights = new float[2 * count];
            for (int i = 0; i < count; i++)
            {
                double position = origin + (i + 0.5) / scale - 0.5;
                int first = (int)Math.Floor(position);
                double fraction = position - first;
                for (int k = 0; k < 2; k++)
                {
                    int pixel = first + k, local = pixel - regionStart;
                    bool inside = pixel >= 0 && pixel < imageLength && local >= 0 && local < regionLength;
                    indices[2 * i + k] = inside ? local : 0;
                    weights[2 * i + k] = inside ? (float)(k == 0 ? 1 - fraction : fraction) : 0;
                }
            }
            return (indices, weights);
        }
    }

    /// <summary>Decodes RetinaFace's per-prior box offsets and (background, face) scores for a
    /// <paramref name="width"/>×<paramref name="height"/> input into face boxes in input pixels.</summary>
    internal static List<(Rect Box, float Score)> FacesFromOutput(int width, int height, ReadOnlySpan<float> boxes,
        ReadOnlySpan<float> scores, float threshold)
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
                if (!(score >= threshold)) continue;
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

    /// <summary>The faces among <paramref name="candidates"/>: boxes under <see cref="SmallFace"/> pixels need
    /// <see cref="SmallFaceThreshold"/>, and each face keeps its most confident box.</summary>
    internal static IReadOnlyList<Rect> Faces(IEnumerable<(Rect Box, float Score)> candidates) =>
        Suppress(candidates.Where(candidate =>
            Math.Max(candidate.Box.Width, candidate.Box.Height) >= SmallFace || candidate.Score >= SmallFaceThreshold));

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
