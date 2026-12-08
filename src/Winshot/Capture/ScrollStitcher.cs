using System.Runtime.InteropServices;
using static System.Math;
using Frame = Winshot.ScrollFrameAnalyzer.Frame;
using PixelRange = Winshot.ScrollFrameMatcher.PixelRange;

namespace Winshot;

/// <summary>Appends newly revealed content, holding pinned and independently changing content apart.</summary>
public sealed class ScrollStitcher
{
    public enum Outcome { Appended, NoMovement, Pending, NoMatch }
    public const int ReanchorAfterFailures = 8;

    public BitmapSource Image => image ??= MakeImage();
    public int AppendedStrips { get; private set; }
    /// <summary>What the last frame matched as, for the scroll capture frame dump.</summary>
    internal string LastStep { get; private set; } = "";

    private readonly bool handlesPinnedContent;
    private readonly bool horizontal;
    private readonly double dpi;
    private readonly int width;
    private readonly Frame firstFrame;
    private Frame reference;
    private ScrollFrameMatcher.Samples referenceSamples;
    private byte[] canvas;
    private int height;
    private BitmapSource? image;

    private bool geometryDecided;
    private int bottomRows;
    private int pendingBottomRows;
    private int firstFrameRows;
    private List<Rect> dynamicRegions = [];
    private float[] sideScores = [];
    private List<PixelRange> pastedFirstFrameColumns = [];
    private readonly List<Rect> pointerHoles = [];
    private bool firstFramePointerChecked;
    private bool firstFramePointerRowsSet;
    private bool finished;
    private int rowsToRevisit;
    private int lastShift;
    private int framesSinceReference;
    private int consecutiveFailures;
    private (Frame Frame, ScrollFrameMatcher.Samples Samples, ScrollFrameMatcher.MatchResult Match, Rect? Pointer)? tail;
    private (ScrollFrameMatcher.Samples Samples, ScrollFrameMatcher.MatchResult Match)? smallStep;

    private readonly record struct Side(PixelRange Columns, Color Color);

    public ScrollStitcher(BitmapSource firstFrame, bool handlesPinnedContent = true, bool horizontal = false)
    {
        this.handlesPinnedContent = handlesPinnedContent;
        this.horizontal = horizontal;
        dpi = firstFrame.DpiX;
        reference = this.firstFrame = ReadFrame(firstFrame)
            ?? throw new ArgumentException("A scroll frame must be a 32-bit RGB bitmap.", nameof(firstFrame));
        width = reference.Width;
        height = firstFrameRows = reference.Height;
        referenceSamples = ScrollFrameMatcher.CreateSamples(reference)!;
        canvas = (byte[])reference.Bytes.Clone();
        if (firstFrame.IsFrozen) image = firstFrame;
    }

    /// <summary>
    /// Aligns a frame with the reference. Pointer bounds, when supplied, are in frame pixels. Forward means the
    /// content was scrolled forward (auto-scroll), which settles repeated content that fits several shifts.
    /// </summary>
    public Outcome Add(BitmapSource frame, Rect? pointer = null, bool forward = false)
    {
        if (finished) return Outcome.Pending;
        var pixels = ReadFrame(frame);
        if (pixels == null || pixels.Width != reference.Width || pixels.Height != reference.Height)
            return Outcome.NoMatch;
        if (horizontal && pointer is { IsEmpty: false } p)
            pointer = new Rect(p.Y, p.X, p.Height, p.Width);
        var pointerRows = horizontal ? default : PointerRows(pointer, pixels.Height);
        var samples = ScrollFrameMatcher.CreateSamples(pixels)! with { IgnoredRows = pointerRows };
        if (!firstFramePointerRowsSet)
        {
            // The first frame has no pointer of its own; it was taken with the pointer where the next one has it.
            firstFramePointerRowsSet = true;
            if (reference == firstFrame) referenceSamples = referenceSamples with { IgnoredRows = pointerRows };
        }
        framesSinceReference++;
        int hint = lastShift > 0 ? lastShift * Min(framesSinceReference, ReanchorAfterFailures) : lastShift;
        ScrollFrameMatcher.MatchResult? match;
        bool same = smallStep is { } last && ScrollFrameMatcher.Match(last.Samples, samples, 0, bottomRows) is { Shift: 0 };
        // Nothing moved since the last frame that moved too little to add, as at the end of the content, so this one
        // is where that one was. Matched against the reference again, repeated rows above the end (a run of identical
        // processes) also fit a step a whole row longer, nearer the motion so far.
        if (same) match = smallStep!.Value.Match;
        else match = ScrollFrameMatcher.Match(referenceSamples, samples, hint, bottomRows, forward);
        LastStep = match == null ? $"hint={hint} no match" :
            $"hint={hint} shift={match.Shift} pinned={match.StaticBottomRows} held={bottomRows} dynamic={match.DynamicRects.Count} " +
            $"sides={match.FixedSides.Count} revisit={rowsToRevisit} strips={AppendedStrips}{(same ? " same" : "")}";
        if (match == null)
        {
            // Keep matching against the previous reference across transient failures.
            if (++consecutiveFailures >= ReanchorAfterFailures)
            {
                consecutiveFailures = 0;
                reference = pixels;
                referenceSamples = samples;
                framesSinceReference = 0;
                tail = null;
                smallStep = null;
            }
            return Outcome.NoMatch;
        }
        consecutiveFailures = 0;
        if (match.Shift == 0)
        {
            smallStep = null;
            return Outcome.NoMovement;
        }
        if (Abs(match.Shift) < Max(6, pixels.Height / 24))
        {
            // Too small a step to add yet. The end of the content often moves less than a full step and nothing
            // follows it, so Finish adds the last such step.
            tail = match.Shift >= 6 ? (pixels, samples, match, pointer) : null;
            smallStep = (samples, match);
            return Outcome.Pending;
        }
        tail = null;
        smallStep = null;
        return Commit(pixels, samples, match, pointer);
    }

    /// <summary>Makes a matched frame the reference and adds the rows it brought in.</summary>
    private Outcome Commit(Frame pixels, ScrollFrameMatcher.Samples samples, ScrollFrameMatcher.MatchResult match, Rect? pointer)
    {
        lastShift = match.Shift / Max(1, framesSinceReference);
        if (match.Shift > 0 && lastShift == 0) lastShift = 1;
        var previousFrame = reference;
        reference = pixels;
        referenceSamples = samples;
        framesSinceReference = 0;
        if (match.Shift < 0)
        {
            rowsToRevisit += -match.Shift;
            return Outcome.Pending;
        }
        int grown = 0;
        if (!geometryDecided) DecideGeometry(match);
        else grown = PinnedGrowth(match);
        int revisited = Min(rowsToRevisit, match.Shift);
        rowsToRevisit -= revisited;
        int frameBottom = pixels.Height - bottomRows;
        int newRows = Min(match.Shift - revisited, frameBottom);
        if (newRows <= 0)
        {
            if (grown > 0)
            {
                rowsToRevisit += grown - bottomRows;
                bottomRows = grown;
            }
            return Outcome.Pending;
        }

        var stripRows = new PixelRange(frameBottom - newRows, frameBottom);
        var sides = handlesPinnedContent ? CollectSides(match, stripRows, pixels, previousFrame) : [];
        int frameTop = height + newRows - frameBottom;
        var pastes = new List<Rect>();
        var patches = new List<Rect>();
        if (revisited == 0)
        {
            bool MostlySticky(Rect rect)
            {
                int low = Max(0, (int)rect.Left), high = Min(sideScores.Length, (int)Ceiling(rect.Right));
                return high > low && sideScores.Skip(low).Take(high - low).Count(score => score > 0.2f) * 2 >= high - low;
            }
            foreach (var rect in match.DynamicRects)
            {
                if (rect.Bottom <= frameBottom && !MostlySticky(rect) &&
                    !(pointer is Rect mouse && Intersects(rect, mouse) && rect.Width * rect.Height < 4 * mouse.Width * mouse.Height))
                    TrackRegion(OffsetVertically(rect, frameTop));
            }
            int topGuard = Max(match.FollowingRows.LowerBound, frameBottom / 8);
            var following = ClampedRows(topGuard, Min(match.FollowingRows.UpperBound, frameBottom));
            foreach (var region in dynamicRegions)
            {
                var inFrame = OffsetVertically(region, -frameTop);
                bool Crosses(PixelRange columns) => columns.LowerBound < inFrame.Right && columns.UpperBound > inFrame.Left;
                if (following.Contains(inFrame.Top) && following.Contains(inFrame.Bottom) &&
                    !(pointer is Rect mouse && Intersects(inFrame, mouse)) &&
                    !match.FixedSides.Any(Crosses) && !sides.Any(side => Crosses(side.Columns)) &&
                    !MostlySticky(inFrame))
                    pastes.Add(inFrame);
            }
            PatchPointer(match, sides, patches, pointer, pixels.Height, frameBottom, newRows, frameTop);
        }

        Append(pixels, stripRows, sides, pastes, patches, pointer, frameBottom,
            ClampedRange(Max(frameBottom / 8, match.FollowingRows.LowerBound), Min(frameBottom, match.FollowingRows.UpperBound)));
        AppendedStrips++;
        foreach (var paste in pastes)
            if (frameTop + paste.Top < firstFrameRows)
                pastedFirstFrameColumns.Add(ClampedRange(Max(0, (int)paste.Left), Min(width, (int)Ceiling(paste.Right))));
        RestoreFirstFrameSidebars();

        if (grown > 0)
        {
            if (revisited == 0) RepairAfterGrowth(grown, pixels, match, sides);
            else
            {
                rowsToRevisit += grown - bottomRows;
                bottomRows = grown;
            }
        }
        return Outcome.Appended;
    }

    private List<Side> CollectSides(ScrollFrameMatcher.MatchResult match, PixelRange stripRows, Frame frame, Frame previous)
    {
        var (judged, carried) = SideFill(match, width, frame.Height);
        bool tallPanel = bottomRows * 2 > frame.Height;
        var columnsToFill = new List<PixelRange>();
        foreach (var columns in judged)
        {
            if (tallPanel && !match.DivergentSides.Any(side => side.Overlaps(columns)))
                columnsToFill.AddRange(StaticColumns(columns, stripRows, frame, previous));
            else
                columnsToFill.Add(columns);
        }
        foreach (var columns in carried)
        {
            if (tallPanel && columns.Count * 8 < width) continue;
            var still = StaticColumns(columns, stripRows, frame, previous);
            if (still.Sum(range => range.Count) * 10 >= columns.Count * 9)
                columnsToFill.Add(columns);
        }
        var result = new List<Side>();
        foreach (var columns in columnsToFill)
            if (BackgroundColor(frame, columns, new(0, frame.Height - bottomRows)) is Color color)
                result.Add(new(columns, color));
        return result;
    }

    private void PatchPointer(ScrollFrameMatcher.MatchResult match, List<Side> sides, List<Rect> patches,
        Rect? pointer, int frameHeight, int frameBottom, int newRows, int frameTop)
    {
        void RecordHole(Rect hit, int imageTop)
        {
            if (hit.IsEmpty || hit.Height < 1) return;
            var band = match.BandPixels;
            int low = Max((int)hit.Left, band.LowerBound), high = Min((int)Ceiling(hit.Right), band.UpperBound);
            if (low >= high) return;
            var segments = new List<PixelRange> { new(low, high) };
            foreach (var side in sides.Select(side => side.Columns).Concat(match.FixedSides))
            {
                var remaining = new List<PixelRange>();
                foreach (var segment in segments)
                {
                    if (!segment.Overlaps(side)) remaining.Add(segment);
                    else
                    {
                        if (segment.LowerBound < side.LowerBound) remaining.Add(new(segment.LowerBound, side.LowerBound));
                        if (side.UpperBound < segment.UpperBound) remaining.Add(new(side.UpperBound, segment.UpperBound));
                    }
                }
                segments = remaining;
            }
            foreach (var segment in segments)
                pointerHoles.Add(new Rect(segment.LowerBound, hit.Top + imageTop, segment.Count, hit.Height));
        }
        if (!firstFramePointerChecked)
        {
            firstFramePointerChecked = true;
            if (pointer is Rect first)
                RecordHole(Rect.Intersect(first, new Rect(0, 0, width, firstFrameRows)), 0);
        }
        var usable = ClampedRows(Max(frameBottom / 8, match.FollowingRows.LowerBound),
            Min(frameBottom - newRows, match.FollowingRows.UpperBound));
        pointerHoles.RemoveAll(hole =>
        {
            var inFrame = OffsetVertically(hole, -frameTop);
            if (!usable.Contains(inFrame.Top) || !usable.Contains(inFrame.Bottom) ||
                (pointer is Rect mouse && Intersects(inFrame, mouse)))
                return false;
            patches.Add(inFrame);
            return true;
        });
        if (pointer is Rect current)
            RecordHole(Rect.Intersect(current, new Rect(0, frameBottom - newRows, width, newRows)), frameTop);
    }

    private void RepairAfterGrowth(int grown, Frame frame, ScrollFrameMatcher.MatchResult match, List<Side> sides)
    {
        int cut = grown - bottomRows, stripRows = height - firstFrameRows;
        if (cut <= 0 || stripRows <= cut)
        {
            rowsToRevisit += Max(0, cut);
            bottomRows = grown;
            return;
        }
        height -= cut;
        image = null;
        bottomRows = grown;
        int top = Max(frame.Height / 8, match.FollowingRows.LowerBound);
        int rows = Min(frame.Height - grown - top, stripRows - cut);
        if (rows <= 0) return;
        CopyRect(frame, 0, frame.Height - grown - rows, width, rows, height - rows);
        FillSides(sides, height - rows, height);
    }

    private void RestoreFirstFrameSidebars()
    {
        if (pastedFirstFrameColumns.Count == 0 || sideScores.Length != width) return;
        int rows = Min(Min(firstFrameRows, firstFrame.Height), height);
        var remaining = new List<PixelRange>();
        foreach (var pasted in pastedFirstFrameColumns)
        {
            int start = -1;
            bool kept = false;
            for (int x = pasted.LowerBound; x <= pasted.UpperBound; x++)
            {
                if (x < pasted.UpperBound && sideScores[x] > 0.7f)
                {
                    if (start < 0) start = x;
                }
                else
                {
                    if (start >= 0 && rows > 0) CopyRect(firstFrame, start, 0, x - start, rows, 0);
                    start = -1;
                    if (x < pasted.UpperBound) kept = true;
                }
            }
            if (kept) remaining.Add(pasted);
        }
        pastedFirstFrameColumns = remaining;
    }

    public static PixelRange ClampedRange(int low, int high) => new(low, Max(low, high));

    public readonly record struct ClosedRows(double LowerBound, double UpperBound)
    {
        public bool Contains(double row) => row >= LowerBound && row <= UpperBound;
    }

    public static ClosedRows ClampedRows(int low, int high) => new(low, Max(low, high));

    /// <summary>Returns the final image, adding the held-back bottom banner once.</summary>
    public BitmapSource Finish()
    {
        if (!finished && tail is { } last)
        {
            tail = null;
            Commit(last.Frame, last.Samples, last.Match, last.Pointer);
        }
        if (!finished && geometryDecided && bottomRows > 0)
            Append(reference, new(reference.Height - bottomRows, reference.Height), [], [], [], null, 0, default);
        finished = true;
        return Image;
    }

    private (List<PixelRange> Judged, List<PixelRange> Carried) SideFill(ScrollFrameMatcher.MatchResult match,
        int width, int frameHeight)
    {
        if (sideScores.Length != width) sideScores = new float[width];
        var fixedNow = new bool[width];
        foreach (var range in match.FixedSides)
            fixedNow.AsSpan(Max(0, range.LowerBound), Min(width, range.UpperBound) - Max(0, range.LowerBound)).Fill(true);
        var diverging = new bool[width];
        foreach (var range in match.DivergentSides)
            diverging.AsSpan(Max(0, range.LowerBound), Min(width, range.UpperBound) - Max(0, range.LowerBound)).Fill(true);
        bool strict = bottomRows * 2 > frameHeight;
        var fill = new bool[width];
        var carry = new bool[width];
        for (int x = 0; x < width; x++)
        {
            float previous = sideScores[x];
            sideScores[x] = 0.5f * previous + (fixedNow[x] ? 0.5f : -0.5f);
            fill[x] = fixedNow[x] && (diverging[x] || (strict ? previous > 0.2f : previous > -0.6f));
            carry[x] = fixedNow[x] ? !fill[x] : !strict && previous > 0.7f;
        }
        return (Runs(fill, 0, 1, width), Runs(carry, 0, 1, width));
    }

    private static List<PixelRange> Runs(IReadOnlyList<bool> flags, int origin, int step, int upperBound)
    {
        var ranges = new List<PixelRange>();
        int? start = null;
        for (int i = 0; i <= flags.Count; i++)
        {
            int x = origin + i * step;
            if (i < flags.Count && flags[i]) start ??= x;
            else if (start is int first)
            {
                ranges.Add(new(first, Min(upperBound, x)));
                start = null;
            }
        }
        return ranges;
    }

    private void TrackRegion(Rect rect)
    {
        var others = new List<Rect>();
        foreach (var region in dynamicRegions)
        {
            var margin = Rect.Inflate(region, 16, 16);
            if (Intersects(margin, rect)) rect.Union(region);
            else others.Add(region);
        }
        others.Add(rect);
        dynamicRegions = others;
    }

    private int PinnedGrowth(ScrollFrameMatcher.MatchResult match)
    {
        if (!handlesPinnedContent) return 0;
        int seen = HeldRows(match.StaticBottomRows, reference.Height);
        int grown = seen > bottomRows && pendingBottomRows > bottomRows ? Min(seen, pendingBottomRows) : 0;
        pendingBottomRows = seen > bottomRows ? seen : 0;
        return grown;
    }

    public static int HeldRows(int staticRows, int height) =>
        staticRows > 0 ? Min(height * 3 / 4, staticRows + Max(4, height / 60)) : 0;

    private void DecideGeometry(ScrollFrameMatcher.MatchResult match)
    {
        geometryDecided = true;
        if (!handlesPinnedContent) return;
        bottomRows = HeldRows(match.StaticBottomRows, height);
        if (bottomRows <= 0) return;
        height -= bottomRows;
        firstFrameRows = height;
        image = null;
    }

    public static List<PixelRange> StaticColumns(PixelRange columns, PixelRange rows, BitmapSource frame, BitmapSource previous) =>
        StaticColumns(columns, rows, ScrollFrameAnalyzer.FrameFor(frame), ScrollFrameAnalyzer.FrameFor(previous));

    private static List<PixelRange> StaticColumns(PixelRange columns, PixelRange rows, Frame? frame, Frame? previous)
    {
        if (frame is not { } a || previous is not { } b || a.Width != b.Width || a.Height != b.Height ||
            rows.IsEmpty || columns.IsEmpty)
            return [columns];
        const int step = 2;
        int rowStep = Max(1, rows.Count / 48);
        var still = new List<bool>();
        for (int x = columns.LowerBound; x < columns.UpperBound; x += step)
        {
            int changed = 0, samples = 0;
            for (int y = rows.LowerBound; y < rows.UpperBound; y += rowStep)
            {
                if (a.Luma(x, y) is not int p || b.Luma(x, y) is not int q) continue;
                samples++;
                if (Abs(p - q) > 8) changed++;
            }
            still.Add(changed * 20 <= samples);
        }
        var ranges = Runs(still, columns.LowerBound, step, columns.UpperBound);
        ranges.RemoveAll(range => range.Count < 2);
        return ranges;
    }

    public static Color? BackgroundColor(BitmapSource image, PixelRange columns, PixelRange? rows = null) =>
        ScrollFrameAnalyzer.FrameFor(image) is { } frame ? BackgroundColor(frame, columns, rows) : null;

    private static Color? BackgroundColor(Frame frame, PixelRange columns, PixelRange? rows)
    {
        if (columns.IsEmpty) return null;
        var area = rows is { IsEmpty: false } scan ? scan : new PixelRange(0, frame.Height);
        var buckets = new Dictionary<int, (int Count, int Red, int Green, int Blue)>();
        int columnStep = Max(1, columns.Count / 24), rowStep = Max(1, area.Count / 64);
        for (int y = area.LowerBound; y < area.UpperBound; y += rowStep)
        {
            for (int x = columns.LowerBound; x < Min(columns.UpperBound, frame.Width); x += columnStep)
            {
                if (frame.Offset(x, y) is not int offset) continue;
                int red = frame.Bytes[offset + 2], green = frame.Bytes[offset + 1], blue = frame.Bytes[offset];
                int key = ((red >> 3) << 10) | ((green >> 3) << 5) | (blue >> 3);
                var sum = buckets.GetValueOrDefault(key);
                buckets[key] = (sum.Count + 1, sum.Red + red, sum.Green + green, sum.Blue + blue);
            }
        }
        if (buckets.Count == 0) return null;
        var mode = buckets.Values.MaxBy(bucket => bucket.Count);
        byte Channel(int total) => (byte)Round((double)total / mode.Count, MidpointRounding.AwayFromZero);
        return Color.FromRgb(Channel(mode.Red), Channel(mode.Green), Channel(mode.Blue));
    }

    private void Append(Frame frame, PixelRange stripRows, List<Side> sides, List<Rect> pastes,
        List<Rect> patches, Rect? pointer, int frameBottom, PixelRange followingRows)
    {
        int top = height, totalHeight = checked(height + stripRows.Count);
        int needed = checked(width * totalHeight * 4);
        if (needed > canvas.Length)
            Array.Resize(ref canvas, (int)Min(Array.MaxLength, Max(needed, canvas.Length + canvas.Length / 2L)));
        height = totalHeight;
        image = null;
        CopyRect(frame, 0, stripRows.LowerBound, width, stripRows.Count, top);
        FillSides(sides, top, totalHeight);

        int frameTop = totalHeight - frameBottom;
        if (frameTop < 0) return;
        foreach (var paste in pastes.Select(rect => ConsistentRegion(rect, followingRows, frame, frameTop, frameBottom)).ToArray())
            if (paste is Rect rect && !(pointer is Rect mouse && Intersects(rect, mouse)))
                CopyPiece(frame, rect, frameTop);
        foreach (var patch in patches)
            CopyPiece(frame, patch, frameTop);
    }

    private Rect? ConsistentRegion(Rect rect, PixelRange following, Frame frame, int frameTop, int frameBottom)
    {
        // A genuine dynamic region is surrounded by scrolling content that
        // already lines up. Widen a partial detection until it has that boundary.
        int top = (int)rect.Top, bottom = (int)rect.Bottom, left = (int)rect.Left, right = (int)rect.Right;
        int limit = Max(480, frameBottom / 2);
        const int step = 8, band = 6;
        var start = (Top: top, Bottom: bottom, Left: left, Right: right);

        bool? Mismatch(PixelRange rows, PixelRange columns)
        {
            int rowStep = Max(1, rows.Count / 8), columnStep = Max(1, columns.Count / 64);
            int difference = 0, samples = 0;
            for (int row = rows.LowerBound; row < rows.UpperBound; row += rowStep)
            {
                if (row < 0 || row >= frameBottom || frameTop + row >= height) continue;
                for (int x = columns.LowerBound; x < columns.UpperBound; x += columnStep)
                {
                    if ((uint)x >= width || frame.Luma(x, row) is not int value) continue;
                    difference += Abs(value - ScrollFrameAnalyzer.Luma(canvas, ((frameTop + row) * width + x) * 4));
                    samples++;
                }
            }
            return samples >= 8 ? difference > samples * 3 : null;
        }
        bool HasDetail(PixelRange rows, PixelRange columns)
        {
            int columnStep = Max(1, columns.Count / 96);
            for (int row = Max(0, rows.LowerBound); row < Min(rows.UpperBound, frameBottom); row++)
            {
                int low = 255, high = 0;
                for (int x = columns.LowerBound; x < columns.UpperBound; x += columnStep)
                {
                    if (frame.Luma(x, row) is not int value) continue;
                    low = Min(low, value);
                    high = Max(high, value);
                }
                if (high - low > 40) return true;
            }
            return false;
        }

        for (int i = 0; i < limit / step; i++)
        {
            var before = (top, bottom, left, right);
            if (Mismatch(new(top - band, top), new(left, right)) == true) top -= step;
            if (Mismatch(new(bottom, bottom + band), new(left, right)) == true) bottom += step;
            if (Mismatch(new(top, bottom), new(left - band, left)) == true) left -= step;
            if (Mismatch(new(top, bottom), new(right, right + band)) == true) right += step;
            if (before == (top, bottom, left, right)) break;
            if (top < following.LowerBound || bottom > following.UpperBound || left < 0 || right > width ||
                start.Top - top > limit || bottom - start.Bottom > limit || start.Left - left > limit || right - start.Right > limit)
                return null;
        }
        if (Mismatch(new(top - band, top), new(left, right)) != false ||
            Mismatch(new(bottom, bottom + band), new(left, right)) != false)
            return null;
        if (!HasDetail(new(top - 2 * band, top), new(left, right)) &&
            !HasDetail(new(bottom, bottom + 2 * band), new(left, right)))
            return null;
        return new Rect(left, top, right - left, bottom - top);
    }

    private void CopyPiece(Frame frame, Rect rect, int frameTop)
    {
        int left = Max(0, (int)Floor(rect.Left)), right = Min(width, (int)Ceiling(rect.Right));
        int top = Max(0, (int)Floor(rect.Top));
        int bottom = Min(Min(frame.Height, height - frameTop), (int)Ceiling(rect.Bottom));
        if (left < right && top < bottom)
            CopyRect(frame, left, top, right - left, bottom - top, frameTop + top);
    }

    private void CopyRect(Frame frame, int left, int sourceTop, int columns, int rows, int targetTop)
    {
        int stride = width * 4, length = columns * 4;
        if (left == 0 && length == stride && frame.BytesPerRow == stride)
        {
            frame.Bytes.AsSpan(sourceTop * stride, rows * stride).CopyTo(canvas.AsSpan(targetTop * stride));
            return;
        }
        for (int y = 0; y < rows; y++)
            frame.Bytes.AsSpan((sourceTop + y) * frame.BytesPerRow + left * 4, length)
                .CopyTo(canvas.AsSpan((targetTop + y) * stride + left * 4, length));
    }

    private void FillSides(IEnumerable<Side> sides, int top, int bottom)
    {
        var pixels = MemoryMarshal.Cast<byte, uint>(canvas.AsSpan());
        foreach (var side in sides)
        {
            uint color = 0xFF000000u | ((uint)side.Color.R << 16) | ((uint)side.Color.G << 8) | side.Color.B;
            for (int y = top; y < bottom; y++)
                pixels.Slice(y * width + side.Columns.LowerBound, side.Columns.Count).Fill(color);
        }
    }

    private Frame? ReadFrame(BitmapSource bitmap)
    {
        var frame = ScrollFrameAnalyzer.FrameFor(bitmap);
        if (frame == null || !horizontal) return frame;
        return ScrollFrameAnalyzer.FrameFor(Transpose(frame.Bytes, frame.Width, frame.Height),
            frame.Height, frame.Width, frame.Height * 4);
    }

    private BitmapSource MakeImage() => horizontal
        ? BitmapUtil.FromBgraPixels(Transpose(canvas, width, height), height, width, dpi)
        : BitmapUtil.FromBgraPixels(canvas, width, height, dpi);

    // Swapping axes preserves exact pixels and lets horizontal captures use
    // the same registration, pinned-content and backtracking rules.
    private static byte[] Transpose(byte[] bytes, int width, int height)
    {
        var result = new byte[checked(width * height * 4)];
        var source = MemoryMarshal.Cast<byte, uint>(bytes);
        var target = MemoryMarshal.Cast<byte, uint>(result.AsSpan());
        const int tile = 32;
        for (int top = 0; top < height; top += tile)
            for (int left = 0; left < width; left += tile)
                for (int y = top; y < Min(height, top + tile); y++)
                    for (int x = left; x < Min(width, left + tile); x++)
                        target[x * height + y] = source[y * width + x];
        return result;
    }

    /// <summary>The rows a hovered list row can light up around the pointer, unless they are much of the frame.</summary>
    private static PixelRange PointerRows(Rect? pointer, int height)
    {
        if (pointer is not { IsEmpty: false } rect) return default;
        int top = Max(0, (int)Floor(rect.Top)), bottom = Min(height, (int)Ceiling(rect.Bottom));
        return bottom > top && (bottom - top) * 4 <= height ? new(top, bottom) : default;
    }

    private static Rect OffsetVertically(Rect rect, int offset) => new(rect.X, rect.Y + offset, rect.Width, rect.Height);
    private static bool Intersects(Rect a, Rect b) =>
        !a.IsEmpty && !b.IsEmpty && a.Left < b.Right && a.Right > b.Left && a.Top < b.Bottom && a.Bottom > b.Top;
}
