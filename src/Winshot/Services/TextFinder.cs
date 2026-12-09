namespace Winshot;

/// <summary>Text found in an image: boxes covering each line (for All Text) and the lines read (for sensitive data).</summary>
public sealed record FoundText(IReadOnlyList<Rect> Boxes, IReadOnlyList<OCRTextObservation> Lines);

/// <summary>
/// Finds text for Auto-Redact (macshot boxes the lines Vision's text recognition reads). Windows OCR alone drops short
/// words and light text on colour, and its word boxes are short and often start a letter or two late; PaddleOCR's text
/// detector finds that text, but takes icons for text too. So the detector says where text may be and Windows OCR
/// decides what is text: a region OCR read is text, letters joined to its words are part of them, and anything else
/// in the region, like a word OCR dropped, must read as text from its own crop. A region OCR didn't read at all must
/// too. An icon reads as nothing and is left out. Without the detector, this is OCR alone.
/// </summary>
public static class TextFinder
{
    // Crops are enlarged to about 48 pixels tall for Windows OCR (which won't read a lone digit at any size).
    private const double CropTextHeight = 48;
    private const int CropMargin = 8, StretchMargin = 3;
    // Letters and words of one line are closer than this many line heights (OCR's word boxes are about the letters'
    // height, and a space is about a third of that); an icon sits further from the label beside it.
    private const double JoinedGap = 0.42;
    // OCR's word boxes cover roughly the letters' middle; the box grows this many line heights up and down.
    private const double LetterReach = 0.6;
    // Bounds the time spent on screenshots with very many regions OCR didn't read.
    private const int MaxCropReads = 400;

    public static async Task<FoundText> FindAsync(BitmapSource image, CancellationToken cancellationToken = default)
    {
        if (!image.IsFrozen) image = (BitmapSource)image.GetCurrentValueAsFrozen();
        var detection = TextDetection.DetectTextAsync(image, cancellationToken);
        IReadOnlyList<OCRTextObservation> lines;
        try { lines = await VisionOCR.PerformTextRecognitionAsync(image, cancellationToken: cancellationToken).ConfigureAwait(false); }
        catch (Exception error) when (!cancellationToken.IsCancellationRequested)
        {
            Log.Debug($"OCR failed: {error.GetType().Name}");
            lines = [];
        }
        if (await detection.ConfigureAwait(false) is not { } regions)
            return new FoundText(lines.Select(line => line.BoundingBox).ToArray(), lines);
        int reads = 0;
        return await Combine(lines, regions,
            async (rect, inward) => ++reads > MaxCropReads ? [] : await ReadCropAsync(image, rect, inward, cancellationToken).ConfigureAwait(false),
            band => InkColumns(image, band)).ConfigureAwait(false);
    }

    /// <summary>Reads the text in a crop (lines in image pixels; none when it holds no text). The second argument says
    /// which side of the crop faces a word already read (−1 left, 1 right, 0 none); no margin is added there.</summary>
    internal delegate Task<IReadOnlyList<OCRTextObservation>> CropReader(Rect rect, int inward);

    /// <summary>
    /// Text from OCR's <paramref name="lines"/> and the detector's <paramref name="regions"/>. <paramref name="ink"/>
    /// tells, for each pixel column of a band, whether it holds anything but the band's background.
    /// <list type="bullet">
    /// <item>A region holding OCR words is boxed across them, a little taller than OCR's boxes. At either end, columns
    /// joined to the words by ink (letters OCR's box cut off) join the box; what lies past a gap joins only if its own
    /// crop reads as text (a word OCR dropped), and otherwise stays out (an icon).</item>
    /// <item>A region holding no OCR words is boxed only if its crop reads as text.</item>
    /// <item>OCR words outside every region are boxed as they are.</item>
    /// </list>
    /// The lines returned are OCR's, with word boxes fitted to the regions, followed by the text read from crops.
    /// </summary>
    internal static async Task<FoundText> Combine(IReadOnlyList<OCRTextObservation> lines, IReadOnlyList<Rect> regions,
        CropReader read, Func<Int32Rect, bool[]> ink)
    {
        // A lone letter or symbol isn't evidence of text: Windows OCR reads circles as "O", folders as "D", chevrons
        // as "v" and so on. Words of two or more letters or digits are, and so is anything with a digit (counts).
        async Task<IReadOnlyList<OCRTextObservation>> ReadText(Rect rect, int inward) =>
            (await read(rect, inward).ConfigureAwait(false)).Where(line => IsText(line.Text)).ToArray();
        var words = lines.SelectMany(line => line.Words).Where(word => !word.Bounds.IsEmpty && IsText(word.Text))
            .Select(word => word.Bounds).ToList();
        var placed = new bool[words.Count];
        var boxes = new List<Rect>();
        var readLines = new List<OCRTextObservation>();
        foreach (var region in regions)
        {
            var inside = new List<Rect>();
            for (int i = 0; i < words.Count; i++)
            {
                var word = words[i];
                if (!region.Contains(new Point(word.X + word.Width / 2, word.Y + word.Height / 2))) continue;
                inside.Add(word);
                placed[i] = true;
            }
            if (inside.Count == 0)
            {
                var text = await ReadText(region, 0).ConfigureAwait(false);
                if (text.Count == 0) continue;
                boxes.Add(region);
                readLines.AddRange(text);
                continue;
            }

            double left = inside.Min(word => word.Left), right = inside.Max(word => word.Right);
            double wordsTop = inside.Min(word => word.Top), wordsBottom = inside.Max(word => word.Bottom);
            double letter = inside.Select(word => word.Height).Order().ElementAt(inside.Count / 2);
            double top = Math.Max(region.Top, wordsTop - LetterReach * letter);
            double bottom = Math.Min(region.Bottom, wordsBottom + LetterReach * letter);
            // The region's columns, in the rows of its words.
            int bandLeft = (int)Math.Floor(Math.Min(region.Left, left)), bandRight = (int)Math.Ceiling(Math.Max(region.Right, right));
            var band = new Int32Rect(bandLeft, (int)Math.Floor(wordsTop), bandRight - bandLeft,
                Math.Max(1, (int)Math.Ceiling(wordsBottom) - (int)Math.Floor(wordsTop)));
            var columns = ink(band);
            int gap = Math.Max(2, (int)Math.Round(JoinedGap * letter));

            int first = (int)Math.Floor(left) - bandLeft, last = (int)Math.Ceiling(right) - 1 - bandLeft;
            // What lies past a gap is read with the gap's blank columns as its margin on the words' side.
            var (start, nearStart, farStart) = Joined(columns, first, -1, gap);
            if (nearStart >= 0)
            {
                var text = await ReadText(new Rect(bandLeft + farStart, top, start - farStart, bottom - top), 1).ConfigureAwait(false);
                if (text.Count > 0) { start = farStart; readLines.AddRange(text); }
            }
            var (end, nearEnd, farEnd) = Joined(columns, last, 1, gap);
            if (nearEnd >= 0)
            {
                var text = await ReadText(new Rect(bandLeft + end + 1, top, farEnd - end, bottom - top), -1).ConfigureAwait(false);
                if (text.Count > 0) { end = farEnd; readLines.AddRange(text); }
            }
            double boxLeft = Math.Min(left, bandLeft + start), boxRight = Math.Max(right, bandLeft + end + 1);
            boxes.Add(new Rect(boxLeft, top, boxRight - boxLeft, bottom - top));
        }
        for (int i = 0; i < words.Count; i++)
            if (!placed[i]) boxes.Add(words[i]);
        return new FoundText(boxes, [.. TextDetection.FitWords(lines, regions), .. readLines]);
    }

    /// <summary>Whether OCR's reading shows text rather than an icon read as a character: two or more letters or digits,
    /// or any digit.</summary>
    internal static bool IsText(string text) => text.Count(char.IsLetterOrDigit) >= 2 || text.Any(char.IsDigit);

    /// <summary>Walks from column <paramref name="from"/> in <paramref name="step"/> direction while ink continues
    /// with gaps of fewer than <paramref name="gap"/> columns. Returns the last inked column reached (or
    /// <paramref name="from"/>), and the nearest and farthest inked columns past the gap where the walk stopped (−1
    /// when nothing lies beyond).</summary>
    internal static (int Reached, int Near, int Far) Joined(bool[] columns, int from, int step, int gap)
    {
        int reached = from, blank = 0, near = -1, far = -1;
        for (int x = from + step; x >= 0 && x < columns.Length; x += step)
        {
            if (!columns[x]) { blank++; continue; }
            if (near < 0 && blank >= gap) near = x;
            if (near >= 0) far = x;
            else reached = x;
            blank = 0;
        }
        return (reached, near, far);
    }

    /// <summary>For each pixel column of <paramref name="band"/>, whether it holds a pixel clearly unlike the band's
    /// most common colour (its background).</summary>
    private static bool[] InkColumns(BitmapSource image, Int32Rect band)
    {
        int left = Math.Clamp(band.X, 0, image.PixelWidth), top = Math.Clamp(band.Y, 0, image.PixelHeight);
        int right = Math.Clamp(band.X + band.Width, left, image.PixelWidth), bottom = Math.Clamp(band.Y + band.Height, top, image.PixelHeight);
        var columns = new bool[band.Width];
        if (right - left < 1 || bottom - top < 1) return columns;
        var pixels = BitmapUtil.GetBgraPixels(BitmapUtil.Crop(image, new Int32Rect(left, top, right - left, bottom - top)), out int stride);
        int width = right - left, height = bottom - top;
        var counts = new Dictionary<int, int>();
        for (int y = 0; y < height; y++)
        for (int x = 0; x < width; x++)
        {
            int p = y * stride + x * 4;
            int key = (pixels[p] >> 4) | (pixels[p + 1] >> 4 << 4) | (pixels[p + 2] >> 4 << 8);
            counts[key] = counts.GetValueOrDefault(key) + 1;
        }
        int background = counts.MaxBy(pair => pair.Value).Key;
        int b = (background & 15) * 16 + 8, g = (background >> 4 & 15) * 16 + 8, r = (background >> 8 & 15) * 16 + 8;
        for (int x = 0; x < width; x++)
        for (int y = 0; y < height; y++)
        {
            int p = y * stride + x * 4;
            if (Math.Abs(pixels[p] - b) + Math.Abs(pixels[p + 1] - g) + Math.Abs(pixels[p + 2] - r) <= 72) continue;
            columns[left - band.X + x] = true;
            break;
        }
        return columns;
    }

    /// <summary>OCR's lines in a crop of <paramref name="rect"/>, enlarged until the crop is about 48 pixels tall, in
    /// image pixels. A small margin goes around it except on the side facing a word already read
    /// (<paramref name="inward"/>), so that word's letters aren't read as this text.</summary>
    private static async Task<IReadOnlyList<OCRTextObservation>> ReadCropAsync(BitmapSource image, Rect rect, int inward,
        CancellationToken token)
    {
        int side = inward == 0 ? CropMargin : StretchMargin;
        int left = Math.Clamp((int)Math.Floor(rect.Left) - (inward == -1 ? 0 : CropMargin), 0, image.PixelWidth);
        int top = Math.Clamp((int)Math.Floor(rect.Top) - side, 0, image.PixelHeight);
        int right = Math.Clamp((int)Math.Ceiling(rect.Right) + (inward == 1 ? 0 : CropMargin), left, image.PixelWidth);
        int bottom = Math.Clamp((int)Math.Ceiling(rect.Bottom) + side, top, image.PixelHeight);
        if (right - left < 2 || bottom - top < 2) return [];
        BitmapSource crop = BitmapUtil.Crop(image, new Int32Rect(left, top, right - left, bottom - top));
        double scale = Math.Clamp(CropTextHeight / Math.Max(1, rect.Height), 1, 6);
        if (scale > 1) crop = BitmapUtil.Resize(crop, (int)Math.Round(crop.PixelWidth * scale), (int)Math.Round(crop.PixelHeight * scale));
        double sx = (double)(right - left) / crop.PixelWidth, sy = (double)(bottom - top) / crop.PixelHeight;
        IReadOnlyList<OCRTextObservation> found;
        try { found = await VisionOCR.RecognizeAsync(crop, VisionOCR.UserLanguages(), fast: false, token).ConfigureAwait(false); }
        catch (Exception error) when (!token.IsCancellationRequested)
        {
            Log.Debug($"Reading a text crop failed: {error.GetType().Name}");
            return [];
        }
        Rect Map(Rect box) => box.IsEmpty ? box : new Rect(left + box.X * sx, top + box.Y * sy, box.Width * sx, box.Height * sy);
        return found.Where(line => IsText(line.Text))
            .Select(line => new OCRTextObservation(line.Text, Map(line.BoundingBox),
                line.Words.Select(word => word with { Bounds = Map(word.Bounds) }).ToArray()))
            .ToArray();
    }
}
