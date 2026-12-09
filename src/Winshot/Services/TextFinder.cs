namespace Winshot;

/// <summary>Text found in an image: a box around each piece of text (for All Text) and its lines, in reading order
/// (for OCR, translation and sensitive data); <c>Lines[i]</c> is the text in <c>Boxes[i]</c>.</summary>
public sealed record FoundText(IReadOnlyList<Rect> Boxes, IReadOnlyList<OCRTextObservation> Lines);

/// <summary>
/// Finds text (macshot uses Vision's text recognition). Windows OCR alone drops short words and light text on colour,
/// and its word boxes are short and often start a letter or two late; PaddleOCR's text detector finds that text, but
/// takes icons for text too. So the detector says where text may be and Windows OCR decides what is text: a region
/// OCR read is text, letters joined to its words by ink are part of them, and anything else in the region, like a word
/// OCR dropped, must read as text from its own crop. A region OCR didn't read at all must too. An icon reads as nothing
/// and is left out. Boxes fit the letters' ink. Without the detector, this is OCR alone.
/// </summary>
public static class TextFinder
{
    // Crops are enlarged to about 48 pixels tall for Windows OCR (which won't read a lone digit at any size).
    private const double CropTextHeight = 48;
    private const int CropMargin = 8, TightMargin = 3;
    // Letters and words of one line are closer than this many line heights (OCR's word boxes are about the letters'
    // height, and a space is about a third of that); an icon sits further from the label beside it.
    private const double JoinedGap = 0.42;
    // Rows of one line's ink are at most this many line heights apart (the dot of an i, accents).
    private const double JoinedRows = 0.15;
    // A box reaching this many line heights past the words OCR read may hold a letter OCR didn't read (a digit is
    // about half a line height wide); it is read again, and the fuller reading kept.
    private const double Unread = 0.4;
    // Bounds the time spent on screenshots with very many regions OCR didn't read.
    private const int MaxCropReads = 400;

    /// <summary>The text in <paramref name="image"/>. With <paramref name="complete"/>, text the boxes cover but OCR
    /// didn't read is read again from crops, so <see cref="FoundText.Lines"/> holds all of it (All Text only needs the
    /// boxes).</summary>
    public static async Task<FoundText> FindAsync(BitmapSource image, bool complete = false, CancellationToken cancellationToken = default)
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
        CropReader read = async (rect, inward) =>
            ++reads > MaxCropReads ? [] : await ReadCropAsync(image, rect, inward, cancellationToken).ConfigureAwait(false);
        var segments = await Combine(lines, regions, read, band => Ink(image, band)).ConfigureAwait(false);
        if (complete) segments = await Complete(segments, read).ConfigureAwait(false);
        var ordered = InReadingOrder(segments);
        return new FoundText(ordered.Select(segment => segment.Box).ToArray(), ordered.Select(segment => segment.Line).ToArray());
    }

    /// <summary>Reads the text in a crop (lines in image pixels; none when it holds no text). The second argument says
    /// which side of the crop faces a word already read (−1 left, 1 right), where no margin is added; 0 for none, and
    /// 2 for a small margin all round (a box already fitted to its text).</summary>
    internal delegate Task<IReadOnlyList<OCRTextObservation>> CropReader(Rect rect, int inward);

    /// <summary>A piece of text: its box, the line read there, and whether the box covers text that line misses.</summary>
    internal sealed record Segment(Rect Box, OCRTextObservation Line, bool Partial);

    private sealed record Word(OCRWord Value, OCRTextObservation Line);

    /// <summary>
    /// Text from OCR's <paramref name="lines"/> and the detector's <paramref name="regions"/>. <paramref name="ink"/>
    /// tells which pixels of a rectangle differ from its background.
    /// <list type="bullet">
    /// <item>A region holding OCR words is boxed across them. At either end, ink joined to the words (letters OCR's box
    /// cut off) joins the box; what lies past a gap joins only if its own crop reads as text (a word OCR dropped), and
    /// otherwise stays out (an icon). The box's height is the ink of those letters.</item>
    /// <item>A region holding no OCR words is read from its crop, and boxed the same way around what reads as text.</item>
    /// <item>OCR words outside every region are kept as OCR boxed them.</item>
    /// </list>
    /// </summary>
    internal static async Task<List<Segment>> Combine(IReadOnlyList<OCRTextObservation> lines, IReadOnlyList<Rect> regions,
        CropReader read, Func<Int32Rect, InkMask> ink)
    {
        // A lone letter or symbol isn't evidence of text: Windows OCR reads circles as "O", folders as "D", chevrons
        // as "v" and so on. Words of two or more letters or digits are, and so is anything with a digit (counts).
        async Task<IReadOnlyList<OCRTextObservation>> ReadText(Rect rect, int inward) =>
            (await read(rect, inward).ConfigureAwait(false)).Where(line => IsReadText(line.Text) && Within(line.BoundingBox, rect)).ToArray();
        var all = lines.SelectMany(line => line.Words.Select(word => new Word(word, line))).Where(word => !word.Value.Bounds.IsEmpty).ToList();
        var words = all.Where(word => IsText(word.Value.Text)).ToList();
        var placed = new bool[words.Count];
        var segments = new List<Segment>();
        foreach (var region in regions)
        {
            var inside = new List<Word>();
            for (int i = 0; i < words.Count; i++)
            {
                var box = words[i].Value.Bounds;
                if (!region.Contains(new Point(box.X + box.Width / 2, box.Y + box.Height / 2))) continue;
                inside.Add(words[i]);
                placed[i] = true;
            }
            var before = new List<OCRTextObservation>();
            var after = new List<OCRTextObservation>();
            bool readRegion = inside.Count == 0;
            if (readRegion)
            {
                var text = await ReadText(region, 0).ConfigureAwait(false);
                if (text.Count == 0) continue;
                foreach (var line in text)
                    inside.AddRange(line.Words.Where(word => !word.Bounds.IsEmpty).Select(word => new Word(word, line)));
                if (inside.Count == 0) inside.AddRange(text.Select(line => new Word(new OCRWord(line.Text, 0, line.BoundingBox), line)));
            }

            double left = inside.Min(word => word.Value.Bounds.Left), right = inside.Max(word => word.Value.Bounds.Right);
            double wordsTop = inside.Min(word => word.Value.Bounds.Top), wordsBottom = inside.Max(word => word.Value.Bounds.Bottom);
            double letter = inside.Select(word => word.Value.Bounds.Height).Order().ElementAt(inside.Count / 2);
            var band = Span(Math.Min(region.Left, left), Math.Min(region.Top, wordsTop), Math.Max(region.Right, right), Math.Max(region.Bottom, wordsBottom));
            var mask = ink(band);
            var columns = mask.Columns((int)Math.Floor(wordsTop), (int)Math.Ceiling(wordsBottom));
            int gap = Math.Max(2, (int)Math.Round(JoinedGap * letter));
            int first = (int)Math.Floor(left) - band.X, last = (int)Math.Ceiling(right) - 1 - band.X;
            double readTop = Math.Max(region.Top, wordsTop - letter), readBottom = Math.Min(region.Bottom, wordsBottom + letter);

            // What lies past a gap is read with the gap's blank columns as its margin on the words' side; a region
            // already read whole has nothing more to read.
            var (start, nearStart, farStart) = Joined(columns, first, -1, gap);
            if (nearStart >= 0 && !readRegion)
            {
                var text = await ReadText(new Rect(band.X + farStart, readTop, start - farStart, readBottom - readTop), 1).ConfigureAwait(false);
                if (text.Count > 0) { start = farStart; before.AddRange(text); }
            }
            var (end, nearEnd, farEnd) = Joined(columns, last, 1, gap);
            if (nearEnd >= 0 && !readRegion)
            {
                var text = await ReadText(new Rect(band.X + end + 1, readTop, farEnd - end, readBottom - readTop), -1).ConfigureAwait(false);
                if (text.Count > 0) { end = farEnd; after.AddRange(text); }
            }
            double boxLeft = Math.Min(left, band.X + start), boxRight = Math.Max(right, band.X + end + 1);
            var (top, bottom) = InkRows(mask, boxLeft, boxRight, wordsTop, wordsBottom, Math.Max(1, (int)Math.Round(JoinedRows * letter)));
            var fitted = new Rect(boxLeft, Math.Min(top, wordsTop), boxRight - boxLeft, Math.Max(bottom, wordsBottom) - Math.Min(top, wordsTop));

            // The text: what was read before the words, the words with any symbols and single letters OCR read among
            // them ("&", "-", "a"), and what was read after them.
            double readLeft = before.Count > 0 ? before.Min(line => line.BoundingBox.Left) : left;
            double readRight = after.Count > 0 ? after.Max(line => line.BoundingBox.Right) : right;
            bool partial = readLeft - fitted.Left > Unread * letter || fitted.Right - readRight > Unread * letter;
            // OCR's words between the readings before and after them (which spell their own stretch).
            double from = before.Count > 0 ? before.Max(line => line.BoundingBox.Right) : double.NegativeInfinity;
            double to = after.Count > 0 ? after.Min(line => line.BoundingBox.Left) : double.PositiveInfinity;
            var spelled = readRegion ? inside : all.Where(word =>
            {
                double middle = word.Value.Bounds.X + word.Value.Bounds.Width / 2;
                return Within(word.Value.Bounds, fitted) && middle > from && middle < to;
            }).ToList();
            if (spelled.Count == 0) spelled = inside;
            segments.Add(new Segment(fitted, Compose(fitted, before, spelled, after), partial));
        }

        // OCR words the detector missed, kept as OCR boxed them, one segment per OCR line.
        foreach (var group in words.Where((_, i) => !placed[i]).GroupBy(word => word.Line))
        {
            var box = Rect.Empty;
            foreach (var word in group) box.Union(word.Value.Bounds);
            segments.Add(new Segment(box, Compose(box, [], group.ToList(), []), false));
        }
        return segments;
    }

    /// <summary>The line read in <paramref name="box"/>: text read before the words, the words (as their OCR lines
    /// spell them), and text read after them; each word's box reaches to the next and to the box's ends.</summary>
    private static OCRTextObservation Compose(Rect box, IReadOnlyList<OCRTextObservation> before, IReadOnlyList<Word> inside,
        IReadOnlyList<OCRTextObservation> after)
    {
        var parts = new List<(string Text, IReadOnlyList<OCRWord> Words)>();
        foreach (var line in before.OrderBy(line => line.BoundingBox.Left)) parts.Add((line.Text, line.Words));
        foreach (var group in inside.GroupBy(word => word.Line).OrderBy(group => group.Min(word => word.Value.Bounds.Left)))
        {
            var ordered = group.OrderBy(word => word.Value.Start).ToList();
            int from = ordered[0].Value.Start, to = ordered[^1].Value.Start + ordered[^1].Value.Text.Length;
            var line = group.Key;
            bool spelled = from >= 0 && to <= line.Text.Length && from < to;
            parts.Add(spelled
                ? (line.Text[from..to], ordered.Select(word => word.Value with { Start = word.Value.Start - from }).ToArray())
                : (string.Join(" ", ordered.Select(word => word.Value.Text)), Respaced(ordered.Select(word => word.Value).ToArray())));
        }
        foreach (var line in after.OrderBy(line => line.BoundingBox.Left)) parts.Add((line.Text, line.Words));

        var text = new System.Text.StringBuilder();
        var placed = new List<OCRWord>();
        foreach (var (partText, partWords) in parts)
        {
            if (text.Length > 0) text.Append(' ');
            int offset = text.Length;
            text.Append(partText);
            placed.AddRange(partWords.Select(word => word with { Start = word.Start + offset }));
        }
        var line0 = new OCRTextObservation(text.ToString(), box, placed);
        return TextDetection.FitWords([line0], [box])[0];
    }

    private static OCRWord[] Respaced(IReadOnlyList<OCRWord> words)
    {
        var result = new OCRWord[words.Count];
        int offset = 0;
        for (int i = 0; i < words.Count; i++)
        {
            result[i] = words[i] with { Start = offset };
            offset += words[i].Text.Length + 1;
        }
        return result;
    }

    /// <summary>Reads again each segment whose box covers text its line misses, and keeps the reading with more
    /// letters and digits.</summary>
    internal static async Task<List<Segment>> Complete(List<Segment> segments, CropReader read)
    {
        var result = new List<Segment>(segments.Count);
        foreach (var segment in segments)
        {
            if (!segment.Partial) { result.Add(segment); continue; }
            var lines = (await read(segment.Box, 2).ConfigureAwait(false)).Where(line => IsReadText(line.Text) && Within(line.BoundingBox, segment.Box)).ToList();
            string text = string.Join(" ", lines.Select(line => line.Text));
            if (text.Count(char.IsLetterOrDigit) <= segment.Line.Text.Count(char.IsLetterOrDigit)) { result.Add(segment); continue; }
            var words = new List<OCRWord>();
            int offset = 0;
            foreach (var line in lines)
            {
                words.AddRange(line.Words.Select(word => word with { Start = word.Start + offset }));
                offset += line.Text.Length + 1;
            }
            var reread = new OCRTextObservation(text, segment.Box, words);
            result.Add(segment with { Line = TextDetection.FitWords([reread], [segment.Box])[0], Partial = false });
        }
        return result;
    }

    /// <summary>Segments in reading order: rows from the top (a segment whose middle is within a row's height joins
    /// it), left to right within a row.</summary>
    internal static List<Segment> InReadingOrder(List<Segment> segments)
    {
        var rows = new List<List<Segment>>();
        foreach (var segment in segments.OrderBy(segment => segment.Box.Top))
        {
            double middle = segment.Box.Top + segment.Box.Height / 2;
            var row = rows.LastOrDefault(row => middle >= row[0].Box.Top && middle <= row[0].Box.Bottom);
            if (row != null) row.Add(segment);
            else rows.Add([segment]);
        }
        return rows.SelectMany(row => row.OrderBy(segment => segment.Box.Left)).ToList();
    }

    /// <summary>Whether <paramref name="box"/>'s middle lies inside <paramref name="area"/>.</summary>
    private static bool Within(Rect box, Rect area) =>
        !box.IsEmpty && area.Contains(new Point(box.X + box.Width / 2, box.Y + box.Height / 2));

    private static Int32Rect Span(double left, double top, double right, double bottom)
    {
        int x = (int)Math.Floor(left), y = (int)Math.Floor(top);
        return new Int32Rect(x, y, Math.Max(1, (int)Math.Ceiling(right) - x), Math.Max(1, (int)Math.Ceiling(bottom) - y));
    }

    /// <summary>The top and bottom of the ink between <paramref name="left"/> and <paramref name="right"/> that the
    /// rows of <paramref name="wordsTop"/>…<paramref name="wordsBottom"/> belong to, with blank runs of fewer than
    /// <paramref name="gap"/> rows inside it; the words' own rows when they hold no ink.</summary>
    internal static (double Top, double Bottom) InkRows(InkMask mask, double left, double right, double wordsTop, double wordsBottom, int gap)
    {
        var rows = mask.Rows((int)Math.Floor(left), (int)Math.Ceiling(right));
        int seedTop = Math.Clamp((int)Math.Floor(wordsTop) - mask.Bounds.Y, 0, rows.Length - 1);
        int seedBottom = Math.Clamp((int)Math.Ceiling(wordsBottom) - 1 - mask.Bounds.Y, seedTop, rows.Length - 1);
        int inkTop = -1, inkBottom = -1;
        for (int y = seedTop; y <= seedBottom; y++)
            if (rows[y]) { if (inkTop < 0) inkTop = y; inkBottom = y; }
        if (inkTop < 0) return (wordsTop, wordsBottom);
        var (up, _, _) = Joined(rows, inkTop, -1, gap + 1);
        var (down, _, _) = Joined(rows, inkBottom, 1, gap + 1);
        return (mask.Bounds.Y + up, mask.Bounds.Y + down + 1);
    }

    /// <summary>Whether OCR's reading shows text rather than an icon read as a character: two or more letters or digits,
    /// or any digit.</summary>
    internal static bool IsText(string text) => text.Count(char.IsLetterOrDigit) >= 2 || text.Any(char.IsDigit);

    /// <summary>Whether a crop's reading shows text: as <see cref="IsText"/>, but not when it is only round shapes
    /// (zeros, O, Q, D), which is how OCR reads a grid or circle icon beside a label ("00").</summary>
    internal static bool IsReadText(string text) =>
        IsText(text) && !text.Where(char.IsLetterOrDigit).All(c => "0oOQD".Contains(c));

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

    /// <summary>Which pixels of <paramref name="rect"/> clearly differ from its most common colour (its background).</summary>
    private static InkMask Ink(BitmapSource image, Int32Rect rect)
    {
        var mask = new bool[rect.Width * rect.Height];
        int left = Math.Clamp(rect.X, 0, image.PixelWidth), top = Math.Clamp(rect.Y, 0, image.PixelHeight);
        int right = Math.Clamp(rect.X + rect.Width, left, image.PixelWidth), bottom = Math.Clamp(rect.Y + rect.Height, top, image.PixelHeight);
        if (right - left < 1 || bottom - top < 1) return new InkMask(rect, mask);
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
        for (int y = 0; y < height; y++)
        for (int x = 0; x < width; x++)
        {
            int p = y * stride + x * 4;
            if (Math.Abs(pixels[p] - b) + Math.Abs(pixels[p + 1] - g) + Math.Abs(pixels[p + 2] - r) > 72)
                mask[(top - rect.Y + y) * rect.Width + left - rect.X + x] = true;
        }
        return new InkMask(rect, mask);
    }

    /// <summary>OCR's lines in a crop of <paramref name="rect"/>, enlarged until the crop is about 48 pixels tall, in
    /// image pixels. A margin goes around it except on the side facing a word already read (<paramref name="inward"/>),
    /// so that word's letters aren't read as this text; a fitted box (2) gets a small one all round.</summary>
    private static async Task<IReadOnlyList<OCRTextObservation>> ReadCropAsync(BitmapSource image, Rect rect, int inward,
        CancellationToken token)
    {
        int around = inward == 0 ? CropMargin : TightMargin;
        int left = Math.Clamp((int)Math.Floor(rect.Left) - (inward == -1 ? 0 : around), 0, image.PixelWidth);
        int top = Math.Clamp((int)Math.Floor(rect.Top) - around, 0, image.PixelHeight);
        int right = Math.Clamp((int)Math.Ceiling(rect.Right) + (inward == 1 ? 0 : around), left, image.PixelWidth);
        int bottom = Math.Clamp((int)Math.Ceiling(rect.Bottom) + around, top, image.PixelHeight);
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
        return found.Select(line => new OCRTextObservation(line.Text, Map(line.BoundingBox),
            line.Words.Select(word => word with { Bounds = Map(word.Bounds) }).ToArray())).ToArray();
    }
}

/// <summary>Which pixels of <see cref="Bounds"/> hold ink (differ from the background).</summary>
internal sealed class InkMask(Int32Rect bounds, bool[] mask)
{
    public Int32Rect Bounds => bounds;

    /// <summary>For each column of <see cref="Bounds"/>, whether it holds ink between image rows
    /// <paramref name="top"/> and <paramref name="bottom"/>.</summary>
    public bool[] Columns(int top, int bottom)
    {
        var columns = new bool[bounds.Width];
        int from = Math.Clamp(top - bounds.Y, 0, bounds.Height), to = Math.Clamp(bottom - bounds.Y, from, bounds.Height);
        for (int x = 0; x < bounds.Width; x++)
        for (int y = from; y < to && !columns[x]; y++)
            columns[x] = mask[y * bounds.Width + x];
        return columns;
    }

    /// <summary>For each row of <see cref="Bounds"/>, whether it holds ink between image columns
    /// <paramref name="left"/> and <paramref name="right"/>.</summary>
    public bool[] Rows(int left, int right)
    {
        var rows = new bool[bounds.Height];
        int from = Math.Clamp(left - bounds.X, 0, bounds.Width), to = Math.Clamp(right - bounds.X, from, bounds.Width);
        for (int y = 0; y < bounds.Height; y++)
        for (int x = from; x < to && !rows[y]; x++)
            rows[y] = mask[y * bounds.Width + x];
        return rows;
    }
}
