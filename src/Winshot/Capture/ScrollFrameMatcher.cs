using static System.Math;

namespace Winshot;

/// <summary>Registers scrolling content while ignoring fixed chrome and independently moving regions.</summary>
public static class ScrollFrameMatcher
{
    public const int MaximumSampledColumns = 320;
    public const int BlockRows = 16;
    public const float UnchangedThreshold = 1.5f;

    /// <summary>A half-open range of rows or columns, including the lower bound.</summary>
    public readonly record struct PixelRange(int LowerBound, int UpperBound)
    {
        public int Count => Max(0, UpperBound - LowerBound);
        public bool IsEmpty => Count == 0;
        public bool Overlaps(PixelRange other) => LowerBound < other.UpperBound && other.LowerBound < UpperBound;
    }

    public sealed record Samples(int[] Columns, int Width, int Height, float[] Values)
    {
        public int ColumnCount => Columns.Length;
        public float Value(int row, int column) => Values[row * ColumnCount + column];
        /// <summary>
        /// Rows under the pointer. A Windows list highlights the row it hovers, and that highlight stays with the
        /// pointer while the rows scroll under it, so these rows say nothing about the motion.
        /// </summary>
        public PixelRange IgnoredRows { get; init; }
        public bool Skips(int row) => row >= IgnoredRows.LowerBound && row < IgnoredRows.UpperBound;
    }

    public static Samples? SamplesOf(BitmapSource image, int maximumColumns = MaximumSampledColumns) =>
        CreateSamples(ScrollFrameAnalyzer.FrameFor(image), maximumColumns);

    internal static Samples? CreateSamples(ScrollFrameAnalyzer.Frame? frame, int maximumColumns = MaximumSampledColumns)
    {
        if (frame == null) return null;
        int count = Max(1, Min(maximumColumns, frame.Width));
        var columns = new int[count];
        for (int i = 0; i < count; i++)
            columns[i] = Min(frame.Width - 1, (int)((i + 0.5) * frame.Width / count));

        var values = new float[frame.Height * count];
        byte[] bytes = frame.Bytes;
        for (int row = 0; row < frame.Height; row++)
        {
            int rowBase = row * frame.BytesPerRow;
            for (int i = 0; i < count; i++)
            {
                int offset = rowBase + columns[i] * 4;
                values[row * count + i] = 0.299f * bytes[offset + 2] + 0.587f * bytes[offset + 1] +
                                         0.114f * bytes[offset];
            }
        }
        return new Samples(columns, frame.Width, frame.Height, values);
    }

    public sealed record MatchResult(int Shift, PixelRange Band, int StaticBottomRows, List<PixelRange> FixedSides)
    {
        public List<Rect> DynamicRects { get; internal set; } = [];
        public PixelRange FollowingRows { get; internal set; }
        public PixelRange BandPixels { get; internal set; }
        public List<PixelRange> DivergentSides { get; } = [];
    }

    /// <param name="forward">The content can only have moved forward (auto-scroll turns the wheel one way).</param>
    public static MatchResult? Match(Samples previous, Samples current, int hint = 0, int pinnedBottom = 0, bool forward = false)
    {
        if (previous.Width != current.Width || previous.Height != current.Height ||
            !previous.Columns.AsSpan().SequenceEqual(current.Columns) || current.Height < 16)
            return null;
        var change = ColumnChange(previous, current);
        if (MovingBand(change) is not { } band)
            return new MatchResult(0, new(0, current.ColumnCount), 0, []);
        if (SpanningBand(change) is { } span && span != band &&
            MatchInBand(previous, current, change, span, hint, pinnedBottom, forward) is { } spanning)
            return spanning;
        return MatchInBand(previous, current, change, band, hint, pinnedBottom, forward);
    }

    /// <summary>
    /// The spacing of equally good shifts when they repeat at a regular interval (repeated lines), else null.
    /// </summary>
    private static int? Period(List<(int Shift, float Cost)> scored, float limit)
    {
        var best = new List<(int Shift, float Cost)>();
        foreach (var entry in scored.Where(entry => entry.Cost <= limit).OrderBy(entry => entry.Shift))
        {
            if (best.Count > 0 && entry.Shift - best[^1].Shift <= 3)
            {
                if (entry.Cost < best[^1].Cost) best[^1] = entry;
            }
            else best.Add(entry);
        }
        if (best.Count < 2) return null;
        int period = Enumerable.Range(1, best.Count - 1).Min(i => best[i].Shift - best[i - 1].Shift);
        if (period < 8) return null;
        for (int i = 1; i < best.Count; i++)
        {
            int gap = best[i].Shift - best[i - 1].Shift;
            if (Abs(gap - (int)Round(gap / (double)period) * period) > 3) return null;
        }
        return period;
    }

    private static MatchResult? MatchInBand(Samples previous, Samples current, float[] change, PixelRange band, int hint,
        int pinnedBottom, bool forward)
    {
        var (prev, cur, kept) = Informative(GetFeatures(previous, band), GetFeatures(current, band));
        float level = Texture(cur);
        if (level < 0.3f) return null;

        int height = current.Height;
        int maximumShift = height * 4 / 5, maximumBackShift = height / 2;
        var candidates = CoarseCandidates(prev, cur, maximumShift, maximumBackShift, level);
        var shifts = new List<int>();
        foreach (int candidate in candidates)
        {
            for (int shift = Max(-maximumBackShift, candidate - 6); shift <= Min(maximumShift, candidate + 6); shift++)
                shifts.Add(shift);
        }
        var scored = ScoreBodyShifts(prev, cur, shifts, level);
        if (scored.Count == 0) return null;
        var chosen = scored.MinBy(entry => entry.Cost);

        // Re-score on blocks that at least one candidate explains, so a video
        // or animation cannot pull the result away from the surrounding page.
        var groups = ColumnGroups(cur.Width);
        var centers = new List<int> { chosen.Shift };
        foreach (var entry in scored.OrderBy(entry => entry.Cost))
        {
            if (!centers.All(center => Abs(center - entry.Shift) > 3)) continue;
            centers.Add(entry.Shift);
            if (centers.Count == 5) break;
        }
        if (!centers.Contains(0)) centers.Add(0);
        if (hint >= -maximumBackShift && hint <= maximumShift && centers.All(center => Abs(center - hint) > 3))
            centers.Add(hint);

        var (unexplained, mismatch) = UnexplainedBlocks(prev, cur, centers, groups, level);
        var masked = new List<(int Shift, float Cost)>();
        foreach (int center in centers)
        {
            for (int shift = Max(-maximumBackShift, center - 2); shift <= Min(maximumShift, center + 2); shift++)
            {
                int candidate = shift;
                if (!masked.Exists(entry => entry.Shift == candidate) &&
                    MaskedCost(prev, cur, shift, groups, unexplained, level) is float cost)
                    masked.Add((shift, cost));
            }
        }
        if (masked.Count > 0)
        {
            chosen = masked.MinBy(entry => entry.Cost);
            scored = masked;
        }

        // Repeating content (the same lines over and over) matches equally well a whole period apart, and only the
        // motion tells those shifts apart. Score the one that fits it: nearest the recent motion, or the smallest
        // forward one when the scroll is known to go forward and nothing has moved yet.
        if (Period(scored, chosen.Cost + Max(0.02f * level, chosen.Cost * 0.08f)) is int period)
        {
            int target = hint > 0 || !forward ? hint : ((chosen.Shift % period) + period) % period;
            int nearest = chosen.Shift + (int)Round((target - chosen.Shift) / (double)period) * period;
            bool masking = masked.Count > 0;
            for (int shift = Max(-maximumBackShift, nearest - 2); shift <= Min(maximumShift, nearest + 2); shift++)
            {
                int candidate = shift;
                if (scored.Exists(entry => entry.Shift == candidate)) continue;
                float? cost = masking ? MaskedCost(prev, cur, shift, groups, unexplained, level) : BodyCost(prev, cur, shift, 1, level);
                if (cost is float value) scored.Add((shift, value));
            }
        }

        // Thin overlaps can falsely match a large jump or a reversal while
        // scrolling steadily. Require stronger evidence for those shifts.
        if (hint > 0)
        {
            long plausible = 2L * hint + height / 6;
            if (chosen.Shift > plausible || chosen.Shift < -height / 6)
            {
                var steady = scored.Where(entry => entry.Shift >= 0 && entry.Shift <= plausible)
                    .Select(entry => ((int Shift, float Cost)?)entry).MinBy(entry => entry!.Value.Cost);
                if (steady is { } candidate && candidate.Cost <= chosen.Cost * 1.6f + 0.05f * level)
                    chosen = candidate;
                else if (chosen.Shift < 0 || chosen.Cost > 0.25f * level)
                    return null;
            }
        }
        if (chosen.Cost > 0.45f * level &&
            WithoutDivergentSides(prev, cur, chosen, groups, unexplained, mismatch, level) is { } narrowed)
            chosen = narrowed;
        if (chosen.Cost > 0.45f * level) return null;

        float tolerance = Max(0.02f * level, chosen.Cost * 0.08f);
        // While auto-scroll turns the content forward, a backward shift wins only by being clearly better.
        var tied = scored.Where(entry => entry.Cost <= chosen.Cost + tolerance && Abs(entry.Shift - chosen.Shift) > 3)
            .Append(chosen).ToList();
        chosen = tied.MinBy(entry => (forward && entry.Shift < 0 ? 1 : 0, Abs((long)entry.Shift - hint)));
        // Nearest the motion so far is a period too far where the motion stops: the end of a run of identical rows.
        if (hint > 0 && chosen.Shift > 0 && tied.Count > 1 &&
            FitsMoreRows(prev, cur, tied.Where(entry => entry.Shift < chosen.Shift && (!forward || entry.Shift > 0)).ToList(),
                chosen, pinnedBottom, forward, level, moving: true) is { } fits)
            chosen = fits;
        if (chosen.Shift != 0)
        {
            float? still = scored.Where(entry => entry.Shift == 0).Select(entry => (float?)entry.Cost).FirstOrDefault()
                ?? BodyCost(prev, cur, 0, 1, level);
            if (still < chosen.Cost + 0.1f * level)
                return new MatchResult(0, band, 0, []);
            // Before anything has moved, a value updating in place (a process list's CPU column at the end of the
            // list) can be the only change, and its repeated neighbours ("0%" on every row) match a few rows away
            // too, a shift that moves the changed row into the band it trims off. Staying put fits more rows.
            if (hint == 0 && FitsMoreRows(prev, cur, [(0, still ?? float.MaxValue)], chosen, pinnedBottom, forward: false, level,
                    moving: false) is { Shift: 0 })
                return new MatchResult(0, band, 0, []);
        }

        int bottom = chosen.Shift > 0 ? PinnedBottomRows(previous, current, band, chosen.Shift) : 0;
        var atShift = BlockCosts(prev, cur, chosen.Shift, groups);
        var edges = EdgeBands(atShift, groups.Count, level);
        int sideBottom = height - Min(height * 65 / 100, Max(bottom, pinnedBottom));
        int sideTop = chosen.Shift > 0 ? Min(edges.Top * BlockRows, sideBottom / 2) : 0;
        var result = new MatchResult(chosen.Shift, band, bottom,
            FixedSides(previous, current, band, change, chosen.Shift, new(sideTop, sideBottom)));
        double sampleWidth = (double)current.Width / current.ColumnCount;
        int bandLeft = (int)(band.LowerBound * sampleWidth);
        int bandRight = Min(current.Width, (int)Ceiling(band.UpperBound * sampleWidth));
        result.BandPixels = new(bandLeft, bandRight);
        if (chosen.Shift <= 0) return result;

        int overlapRows = height - chosen.Shift, lastBlock = (overlapRows - 1) / BlockRows;
        int top = Min(overlapRows, edges.Top * BlockRows);
        var bodyRows = new PixelRange(top, Max(top, Min(overlapRows, (lastBlock + 1 - edges.Bottom) * BlockRows)));
        result.FollowingRows = bodyRows;
        int PixelColumn(int index) => current.Columns[band.LowerBound + kept[index]];
        var divergent = DivergentGroups(atShift, groups.Count, chosen.Shift, height, edges, mismatch);

        // Refine the side group's coarse boundary to avoid cutting off text
        // that straddles groups.
        bool Diverges(int column)
        {
            float sum = 0;
            int rows = 0;
            for (int row = bodyRows.LowerBound; row < bodyRows.UpperBound; row++)
            {
                if (cur.Skips(row) || prev.Skips(row + chosen.Shift)) continue;
                sum += Abs(cur.Values[row * cur.Width + column] -
                           prev.Values[(row + chosen.Shift) * cur.Width + column]);
                rows++;
            }
            return rows > 0 && sum / rows > mismatch;
        }
        int Extend(int start, int step, int limit)
        {
            int edge = start, matching = 0;
            for (int column = start + step; column >= 0 && column < cur.Width && Abs(column - start) <= limit; column += step)
            {
                if (Diverges(column))
                {
                    edge = column;
                    matching = 0;
                }
                else if (++matching >= 3) break;
            }
            return edge;
        }
        void AddDivergentSide(PixelRange side)
        {
            if (side.IsEmpty) return;
            result.FixedSides.Add(side);
            result.DivergentSides.Add(side);
        }
        int reach = cur.Width / 4;
        if (divergent.Left is int left)
        {
            int last = Extend(groups[left].UpperBound - 1, 1, reach);
            int right = (int)Ceiling(PixelColumn(last) + sampleWidth / 2);
            AddDivergentSide(new(bandLeft, Min(right, current.Width)));
        }
        if (divergent.Right is int rightGroup)
        {
            int first = Extend(groups[rightGroup].LowerBound, -1, reach);
            int leftPixel = Max(0, (int)(PixelColumn(first) - sampleWidth / 2));
            AddDivergentSide(new(leftPixel, bandRight));
        }
        var excludedGroups = Enumerable.Range(0, groups.Count)
            .Where(group => group <= divergent.Left || group >= divergent.Right).ToHashSet();
        result.DynamicRects = DynamicRects(unexplained, chosen.Shift, height, groups, edges, excludedGroups, PixelColumn, sampleWidth);
        return result;
    }

    /// <summary>
    /// Shifts a period apart through repeated rows score alike because each leaves out the rows it doesn't fit:
    /// where a run of identical processes ends, the different rows fall in the band trimmed off the bottom. Compared
    /// row by row on the rows they all cover, a shift that fits rows the chosen one doesn't is the motion. Between
    /// moving shifts, <paramref name="moving"/> leaves out rows that stayed put (a fixed header): a shift of a
    /// couple of rows still fits their plain parts.
    /// </summary>
    private static (int Shift, float Cost)? FitsMoreRows(Features prev, Features cur, List<(int Shift, float Cost)> tied,
        (int Shift, float Cost) chosen, int pinnedBottom, bool forward, float level, bool moving)
    {
        var candidates = new List<(int Shift, float Cost)> { chosen };
        foreach (var entry in tied.OrderBy(entry => entry.Cost))
            if ((!forward || entry.Shift >= 0 || chosen.Shift < 0) && candidates.All(other => Abs(other.Shift - entry.Shift) > 3))
                candidates.Add(entry);
        if (candidates.Count < 2) return null;
        int height = cur.Height, width = cur.Width;
        int first = candidates.Max(entry => Max(0, -entry.Shift));
        int last = candidates.Min(entry => Min(height, height - Max(0, pinnedBottom) - entry.Shift));
        if (last - first < Max(16, height / 6)) return null;
        // A row fits when it differs by more than rounding: a gradient behind sparse text leaves a residue of up to
        // a level per pixel between rows, which staying put doesn't have.
        float threshold = Max(0.15f * level, 2 * UnchangedThreshold);
        var misses = new int[candidates.Count];
        var missed = new bool[candidates.Count];
        int rows = 0;
        float RowCost(int row, int shift)
        {
            var c = cur.Values.AsSpan(row * width, width);
            var p = prev.Values.AsSpan((row + shift) * width, width);
            float sum = 0;
            for (int column = 0; column < width; column++) sum += Abs(c[column] - p[column]);
            return sum / width;
        }
        for (int row = first; row < last; row++)
        {
            if (cur.Skips(row) || candidates.Any(entry => prev.Skips(row + entry.Shift))) continue;
            if (moving && !prev.Skips(row) && RowCost(row, 0) <= threshold) continue;
            bool fits = false;
            for (int i = 0; i < candidates.Count; i++)
            {
                missed[i] = RowCost(row, candidates[i].Shift) > threshold;
                fits |= !missed[i];
            }
            // Rows no shift fits (a fixed header, something animating) tell nothing.
            if (!fits) continue;
            rows++;
            for (int i = 0; i < candidates.Count; i++)
                if (missed[i]) misses[i]++;
        }
        int best = 0;
        for (int i = 1; i < candidates.Count; i++)
            if (misses[i] < misses[best]) best = i;
        return best != 0 && misses[0] - misses[best] >= Max(8, rows / 20) ? candidates[best] : null;
    }

    public static List<PixelRange> ColumnGroups(int width)
    {
        int count = Min(8, Max(1, width / 8));
        return Enumerable.Range(0, count).Select(i => new PixelRange(i * width / count, (i + 1) * width / count)).ToList();
    }

    public static float?[] BlockCosts(Features prev, Features cur, int shift, IReadOnlyList<PixelRange> groups)
    {
        int blockRowCount = (cur.Height + BlockRows - 1) / BlockRows;
        var sums = new float[blockRowCount * groups.Count];
        var counts = new int[sums.Length];
        int first = Max(0, -shift), last = Min(cur.Height, cur.Height - shift);
        for (int row = first; row < last; row++)
        {
            if (cur.Skips(row) || prev.Skips(row + shift)) continue;
            int curBase = row * cur.Width, prevBase = (row + shift) * cur.Width;
            int block = row / BlockRows * groups.Count;
            for (int i = 0; i < groups.Count; i++)
            {
                var group = groups[i];
                float sum = 0;
                var current = cur.Values.AsSpan(curBase + group.LowerBound, group.Count);
                var previous = prev.Values.AsSpan(prevBase + group.LowerBound, group.Count);
                for (int column = 0; column < current.Length; column++)
                    sum += Abs(current[column] - previous[column]);
                sums[block + i] += sum;
                counts[block + i] += group.Count;
            }
        }
        var costs = new float?[sums.Length];
        for (int i = 0; i < costs.Length; i++)
            if (counts[i] > 0) costs[i] = sums[i] / counts[i];
        return costs;
    }

    public static (bool[] Mask, float Threshold) UnexplainedBlocks(Features prev, Features cur,
        IReadOnlyList<int> centers, IReadOnlyList<PixelRange> groups, float level)
    {
        var perCenter = centers.Select(shift => BlockCosts(prev, cur, shift, groups)).ToArray();
        float quartile = perCenter.Select(costs => costs.OfType<float>().Order().ToArray())
            .Where(defined => defined.Length >= 4).Select(defined => defined[defined.Length / 4]).DefaultIfEmpty().Min();
        float threshold = Max(0.15f * level, quartile * 3);
        var mask = new bool[perCenter.FirstOrDefault()?.Length ?? 0];
        for (int block = 0; block < mask.Length; block++)
        {
            int defined = 0;
            foreach (var costs in perCenter)
            {
                if (costs[block] is not float cost) continue;
                if (cost <= threshold)
                {
                    defined = 0;
                    break;
                }
                defined++;
            }
            mask[block] = defined >= 2;
        }
        return (mask, threshold);
    }

    public static float? MaskedCost(Features prev, Features cur, int shift, IReadOnlyList<PixelRange> groups,
        bool[] excluding, float level)
    {
        int height = cur.Height;
        if (Min(height, height - shift) - Max(0, -shift) < Max(4, height / 5)) return null;
        var costs = BlockCosts(prev, cur, shift, groups);
        var rowCosts = new List<float>();
        int defined = 0;
        for (int row = 0; row < costs.Length; row += groups.Count)
        {
            float sum = 0;
            int used = 0;
            bool any = false;
            for (int group = 0; group < groups.Count; group++)
            {
                int block = row + group;
                if (costs[block] is not float cost) continue;
                any = true;
                defined++;
                if (excluding[block]) continue;
                sum += cost;
                used++;
            }
            if (any) rowCosts.Add(used > 0 ? sum / used : -1);
        }
        var sorted = rowCosts.Where(cost => cost >= 0).Order().ToArray();
        if (sorted.Length == 0) return null;
        float threshold = Max(0.08f * level, sorted[sorted.Length / 2] * 3);
        int bridge = Max(1, 40 / BlockRows);
        int top = EdgeBand(rowCosts, threshold, bridge, fromEnd: false);
        int bottom = Min(EdgeBand(rowCosts, threshold, bridge, fromEnd: true), rowCosts.Count - top);
        float total = 0;
        int count = 0;
        for (int i = top; i < rowCosts.Count - bottom; i++)
        {
            if (rowCosts[i] < 0) continue;
            total += rowCosts[i];
            count++;
        }
        if (count < Max(2, rowCosts.Count / 3) || count * groups.Count < Max(4, defined * 3 / 10) / 2)
            return null;
        return total / count;
    }

    public static (int Shift, float Cost)? WithoutDivergentSides(Features prev, Features cur,
        (int Shift, float Cost) chosen, IReadOnlyList<PixelRange> groups, bool[] unexplained, float mismatch, float level)
    {
        if (chosen.Shift <= 0) return null;
        var atShift = BlockCosts(prev, cur, chosen.Shift, groups);
        var edges = EdgeBands(atShift, groups.Count, level);
        var divergent = DivergentGroups(atShift, groups.Count, chosen.Shift, cur.Height, edges, mismatch);
        if (divergent == (null, null)) return null;
        var excluding = new bool[unexplained.Length];
        for (int i = 0; i < excluding.Length; i++)
            excluding[i] = unexplained[i] || i % groups.Count <= divergent.Left || i % groups.Count >= divergent.Right;
        (int Shift, float Cost)? best = null;
        for (int shift = chosen.Shift - 2; shift <= chosen.Shift + 2; shift++)
            if (MaskedCost(prev, cur, shift, groups, excluding, level) is float cost && (best == null || cost < best.Value.Cost))
                best = (shift, cost);
        return best;
    }

    public static (int? Left, int? Right) DivergentGroups(float?[] costs, int groups, int shift, int height,
        (int Top, int Bottom) edges, float threshold)
    {
        int lastRow = (height - shift - 1) / BlockRows - edges.Bottom;
        if (lastRow - edges.Top + 1 < 4 || groups < 4) return (null, null);
        bool Diverges(int group)
        {
            int high = 0, defined = 0;
            for (int row = edges.Top; row <= lastRow; row++)
            {
                if (costs[row * groups + group] is not float cost) continue;
                defined++;
                if (cost > threshold) high++;
            }
            return defined >= 4 && high * 10 > defined * 6;
        }
        int? left = null, right = null;
        for (int group = 0; group < groups && Diverges(group); group++) left = group;
        for (int group = groups - 1; group > (left ?? -1) && Diverges(group); group--) right = group;
        int count = left.GetValueOrDefault(-1) + 1 + groups - right.GetValueOrDefault(groups);
        return count * 2 < groups ? (left, right) : (null, null);
    }

    public static (int Top, int Bottom) EdgeBands(float?[] costs, int groups, float level)
    {
        var rows = new List<float>();
        for (int row = 0; row < costs.Length; row += groups)
        {
            float sum = 0;
            int count = 0;
            for (int group = 0; group < groups; group++)
            {
                if (costs[row + group] is not float cost) continue;
                sum += cost;
                count++;
            }
            if (count > 0) rows.Add(sum / count);
        }
        if (rows.Count == 0) return (0, 0);
        var sorted = rows.ToArray();
        Array.Sort(sorted);
        float threshold = Max(0.08f * level, sorted[rows.Count / 2] * 3);
        int bridge = Max(1, 40 / BlockRows);
        int top = EdgeBand(rows, threshold, bridge, fromEnd: false);
        int bottom = EdgeBand(rows, threshold, bridge, fromEnd: true);
        return (top > 0 ? top + 1 : 0, bottom > 0 ? bottom + 1 : 0);
    }

    private static int EdgeBand(IReadOnlyList<float> costs, float threshold, int bridge, bool fromEnd)
    {
        int lastBad = -1, cap = costs.Count * 35 / 100;
        for (int i = 0; i < cap; i++)
        {
            if (costs[fromEnd ? costs.Count - 1 - i : i] > threshold) lastBad = i;
            else if (i - lastBad > bridge) break;
        }
        return lastBad + 1;
    }

    public static List<Rect> DynamicRects(bool[] unexplained, int shift, int height,
        IReadOnlyList<PixelRange> groups, (int Top, int Bottom) edges, ISet<int> excludedGroups,
        Func<int, int> pixelColumn, double sampleWidth)
    {
        int columns = groups.Count, rows = unexplained.Length / Max(1, columns);
        int lastRow = (height - shift - 1) / BlockRows;
        var seen = new bool[unexplained.Length];
        var rects = new List<Rect>();
        ReadOnlySpan<(int Row, int Group)> neighbours = [(-1, 0), (1, 0), (0, -1), (0, 1)];
        var stack = new Stack<int>();
        for (int start = 0; start < unexplained.Length; start++)
        {
            if (!unexplained[start] || seen[start]) continue;
            int minRow = int.MaxValue, maxRow = 0, minGroup = int.MaxValue, maxGroup = 0, size = 0;
            stack.Push(start);
            seen[start] = true;
            while (stack.TryPop(out int block))
            {
                int row = block / columns, group = block % columns;
                minRow = Min(minRow, row);
                maxRow = Max(maxRow, row);
                minGroup = Min(minGroup, group);
                maxGroup = Max(maxGroup, group);
                size++;
                foreach (var (dr, dg) in neighbours)
                {
                    int r = row + dr, g = group + dg;
                    if ((uint)r >= rows || (uint)g >= columns) continue;
                    int neighbour = r * columns + g;
                    if (!unexplained[neighbour] || seen[neighbour]) continue;
                    seen[neighbour] = true;
                    stack.Push(neighbour);
                }
            }
            if (minRow <= edges.Top || maxRow >= lastRow - edges.Bottom || size < 2 ||
                Enumerable.Range(minGroup, maxGroup - minGroup + 1).Any(excludedGroups.Contains))
                continue;
            int left = Max(0, (int)(pixelColumn(groups[minGroup].LowerBound) - sampleWidth / 2));
            int right = (int)Ceiling(pixelColumn(groups[maxGroup].UpperBound - 1) + sampleWidth / 2);
            int top = minRow * BlockRows, bottom = Min(height - shift, (maxRow + 1) * BlockRows);
            rects.Add(new Rect(left, top, right - left, bottom - top));
        }
        return rects;
    }

    public static float[] ColumnChange(Samples a, Samples b)
    {
        int count = a.ColumnCount, rows = 0;
        var sums = new float[count];
        for (int row = 0; row < a.Height; row += 2)
        {
            if (a.Skips(row) || b.Skips(row)) continue;
            int rowBase = row * count;
            for (int column = 0; column < count; column++)
                sums[column] += Abs(a.Values[rowBase + column] - b.Values[rowBase + column]);
            rows++;
        }
        for (int column = 0; column < count; column++) sums[column] /= Max(1, rows);
        return sums;
    }

    public static PixelRange? MovingBand(float[] change)
    {
        var runs = new List<PixelRange>();
        int start = -1;
        for (int column = 0; column <= change.Length; column++)
        {
            if (column < change.Length && change[column] > UnchangedThreshold)
            {
                if (start < 0) start = column;
            }
            else if (start >= 0)
            {
                runs.Add(new(start, column));
                start = -1;
            }
        }
        if (runs.Count == 0) return null;
        int gap = Max(2, change.Length * 6 / 100);
        var merged = new List<PixelRange>();
        foreach (var run in runs)
        {
            if (merged.Count > 0 && run.LowerBound - merged[^1].UpperBound <= gap)
                merged[^1] = new(merged[^1].LowerBound, run.UpperBound);
            else
                merged.Add(run);
        }
        int edge = Max(1, change.Length * 3 / 100);
        var candidates = merged.Count > 1
            ? merged.Where(run => run.UpperBound != change.Length || run.Count > edge).ToList()
            : merged;
        int MovingCount(PixelRange run)
        {
            int count = 0;
            for (int column = run.LowerBound; column < run.UpperBound; column++)
                if (change[column] > UnchangedThreshold) count++;
            return count;
        }
        return (candidates.Count > 0 ? candidates : merged).MaxBy(MovingCount);
    }

    /// <summary>
    /// The span from the first to the last sizeable moving run, when there are several. Windows lists (Task Manager,
    /// File Explorer's details view) have blank columns between their filled ones, which don't change while the rows
    /// scroll, so <see cref="MovingBand"/> keeps only the busiest run, and that can be a column of near-identical
    /// values ("0%", "0 MB/s") that lines up at the wrong shift. <see cref="Match"/> tries this span first and falls
    /// back to the busiest run when it doesn't match (a sidebar moving at its own rate).
    /// </summary>
    public static PixelRange? SpanningBand(float[] change)
    {
        var runs = new List<PixelRange>();
        int start = -1, gap = Max(2, change.Length * 6 / 100), sizeable = Max(Max(1, change.Length * 3 / 100), change.Length / 10);
        for (int column = 0; column <= change.Length; column++)
        {
            if (column < change.Length && change[column] > UnchangedThreshold)
            {
                if (start < 0) start = column;
            }
            else if (start >= 0)
            {
                if (runs.Count > 0 && start - runs[^1].UpperBound <= gap) runs[^1] = new(runs[^1].LowerBound, column);
                else runs.Add(new(start, column));
                start = -1;
            }
        }
        var large = runs.Where(run => run.Count >= sizeable).ToList();
        return large.Count > 1 ? new PixelRange(large[0].LowerBound, large[^1].UpperBound) : null;
    }

    public static List<PixelRange> FixedSides(Samples previous, Samples current, PixelRange band,
        float[] fullChange, int shift = 0, PixelRange? rows = null)
    {
        int count = current.ColumnCount;
        var scan = rows ?? new PixelRange(0, current.Height);
        float[] change = fullChange;
        if (scan != new PixelRange(0, current.Height))
        {
            change = new float[count];
            for (int column = 0; column < count; column++)
            {
                float sum = 0;
                int n = 0;
                for (int row = scan.LowerBound; row < scan.UpperBound; row += 2)
                {
                    if (current.Skips(row) || previous.Skips(row)) continue;
                    sum += Abs(current.Value(row, column) - previous.Value(row, column));
                    n++;
                }
                change[column] = n > 0 ? sum / n : fullChange[column];
            }
        }
        int first = Max(scan.LowerBound, -shift), last = Min(scan.UpperBound, current.Height - shift);
        bool IsFixed(int column)
        {
            float low = 255, high = 0;
            for (int row = scan.LowerBound; row < scan.UpperBound; row += 2)
            {
                if (current.Skips(row)) continue;
                float value = current.Value(row, column);
                low = Min(low, value);
                high = Max(high, value);
            }
            if (high - low < 8) return false;
            if (shift == 0 || last - first < 8) return change[column] <= UnchangedThreshold;
            float atShift = 0;
            int compared = 0;
            for (int row = first; row < last; row += 2)
            {
                if (current.Skips(row) || previous.Skips(row + shift)) continue;
                atShift += Abs(current.Value(row, column) - previous.Value(row + shift, column));
                compared++;
            }
            if (compared == 0) return change[column] <= UnchangedThreshold;
            atShift /= compared;
            return (atShift > Max(1, change[column] * 0.3f) && atShift > change[column] + 0.5f) ||
                   (change[column] > UnchangedThreshold && atShift > Max(2, change[column] * 0.3f));
        }
        double step = (double)current.Width / count;
        int bandLeft = (int)(band.LowerBound * step), bandRight = (int)Ceiling(band.UpperBound * step);
        var ranges = new List<PixelRange>();
        bool Extends(int column, bool beyondFirst)
        {
            if (column < 0 || column >= count || change[column] > UnchangedThreshold) return false;
            if (!beyondFirst) return true;
            int top = Max(scan.LowerBound, scan.UpperBound - Max(shift, 0) - 8);
            for (int row = top; row < scan.UpperBound; row++)
                if (Abs(current.Value(row, column) - previous.Value(row, column)) > 24) return false;
            return true;
        }
        void Collect(PixelRange columns, int clampLow, int clampHigh, bool innerIsHigh)
        {
            int start = -1;
            for (int column = columns.LowerBound; column <= columns.UpperBound; column++)
            {
                if (column < columns.UpperBound && IsFixed(column))
                {
                    if (start < 0) start = column;
                    continue;
                }
                if (start < 0) continue;
                // Leave a sample of margin and extend into nearby still
                // columns only where the newly revealed rows stay put.
                int lowSample = start, highSample = column;
                if (innerIsHigh)
                {
                    lowSample = start - 1;
                    while (highSample < column + 6 && Extends(highSample, highSample > column))
                        highSample++;
                }
                else
                {
                    highSample = column + 1;
                    while (lowSample > start - 6 && Extends(lowSample - 1, lowSample < start))
                        lowSample--;
                }
                int low = Max(clampLow, (int)(lowSample * step));
                int high = Min(clampHigh, (int)Ceiling(highSample * step));
                if (high > low) ranges.Add(new(low, high));
                start = -1;
            }
        }
        if (band.LowerBound > 0) Collect(new(0, band.LowerBound), 0, bandLeft, innerIsHigh: true);
        if (band.UpperBound < count) Collect(new(band.UpperBound, count), bandRight, current.Width, innerIsHigh: false);
        return ranges;
    }

    public sealed record Features(int Width, int Height, float[] Values)
    {
        public bool[]? Ignored { get; init; }
        public bool Skips(int row) => Ignored != null && Ignored[row];
    }

    private static bool[]? IgnoredMask(Samples samples)
    {
        var rows = samples.IgnoredRows;
        int low = Max(0, rows.LowerBound), high = Min(samples.Height, rows.UpperBound);
        if (high <= low) return null;
        var mask = new bool[samples.Height];
        mask.AsSpan(low, high - low).Fill(true);
        return mask;
    }

    // Subtract each row's median so a fixed background gradient cancels out.
    public static Features GetFeatures(Samples samples, PixelRange band)
    {
        int width = band.Count;
        var values = new float[samples.Height * width];
        var histogram = new int[256];
        for (int row = 0; row < samples.Height; row++)
        {
            Array.Clear(histogram);
            int rowBase = row * samples.ColumnCount + band.LowerBound;
            for (int column = 0; column < width; column++)
                histogram[Clamp((int)samples.Values[rowBase + column], 0, 255)]++;
            int seen = 0, median = 0;
            for (; median < histogram.Length; median++)
            {
                seen += histogram[median];
                if (seen * 2 >= width) break;
            }
            for (int column = 0; column < width; column++)
                values[row * width + column] = samples.Values[rowBase + column] - median;
        }
        return new(width, samples.Height, values) { Ignored = IgnoredMask(samples) };
    }

    public static float Texture(Features features)
    {
        if (features.Values.Length == 0) return 0;
        float sum = 0;
        for (int i = 0; i < features.Values.Length; i += 3) sum += Abs(features.Values[i]);
        return sum / ((features.Values.Length + 2) / 3);
    }

    public static (Features Previous, Features Current, int[] Kept) Informative(Features prev, Features cur)
    {
        var keep = new List<int>();
        for (int column = 0; column < cur.Width; column++)
        {
            float detail = 0;
            for (int row = 0; row < cur.Height; row += 2)
                detail += Abs(cur.Values[row * cur.Width + column]) + Abs(prev.Values[row * prev.Width + column]);
            if (detail / cur.Height > 1) keep.Add(column);
        }
        if (keep.Count < 8 || keep.Count >= cur.Width) return (prev, cur, Enumerable.Range(0, cur.Width).ToArray());
        Features Select(Features features)
        {
            var values = new float[features.Height * keep.Count];
            for (int row = 0; row < features.Height; row++)
                for (int i = 0; i < keep.Count; i++)
                    values[row * keep.Count + i] = features.Values[row * features.Width + keep[i]];
            return new(keep.Count, features.Height, values) { Ignored = features.Ignored };
        }
        return (Select(prev), Select(cur), [.. keep]);
    }

    public static List<int> CoarseCandidates(Features prev, Features cur, int maximumShift, int maximumBackShift,
        float level)
    {
        const int factor = 4, half = factor / 2;
        int columnStep = Max(1, cur.Width / 96);
        int rows = (cur.Height - half) / factor, width = (cur.Width + columnStep - 1) / columnStep;
        if (rows < 4) return [0];
        Features Reduce(Features features, int phase)
        {
            var values = new float[rows * width];
            bool[]? ignored = features.Ignored == null ? null : new bool[rows];
            for (int row = 0; row < rows; row++)
            {
                if (ignored != null)
                    for (int k = 0; k < factor; k++)
                        ignored[row] |= features.Skips(phase + row * factor + k);
                for (int i = 0; i < width; i++)
                {
                    float sum = 0;
                    for (int k = 0; k < factor; k++)
                        sum += features.Values[(phase + row * factor + k) * features.Width + i * columnStep];
                    values[row * width + i] = sum / factor;
                }
            }
            return new(width, rows, values) { Ignored = ignored };
        }
        var b = Reduce(cur, 0);
        int back = maximumBackShift / factor, forward = maximumShift / factor;
        var shifts = Enumerable.Range(-back, back + forward + 1).ToArray();
        // Blocks of rows line up only for shifts that are whole blocks. Also compare blocks taken half a block
        // lower, for the shifts in between: a list scrolling 90 rows lines up its similar rows (one row more or
        // less) exactly at 48 and 132, and those would otherwise outscore 88 and 92, half a block off.
        var costs = ScoreBodyShifts(Reduce(prev, 0), b, shifts, level, factor)
            .Select(entry => (Shift: entry.Shift * factor, entry.Cost))
            .Concat(ScoreBodyShifts(Reduce(prev, half), b, shifts, level, factor)
                .Select(entry => (Shift: entry.Shift * factor + half, entry.Cost)))
            .Where(entry => entry.Shift >= -maximumBackShift && entry.Shift <= maximumShift);

        var picks = new List<int>();
        foreach (var entry in costs.OrderBy(entry => entry.Cost))
        {
            if (!picks.All(pick => Abs(pick - entry.Shift) > 3 * factor)) continue;
            picks.Add(entry.Shift);
            if (picks.Count == 4) break;
        }
        if (!picks.Contains(0)) picks.Add(0);
        return picks;
    }

    private static List<(int Shift, float Cost)> ScoreBodyShifts(Features prev, Features cur,
        IReadOnlyList<int> shifts, float level, int rowScale = 1)
    {
        var costs = new float?[shifts.Count];
        int workers = Min(4, Environment.ProcessorCount);
        if (workers > 1 && (long)cur.Width * cur.Height * shifts.Count >= 12_000_000)
        {
            // Independent candidates can run in parallel. Keep the same
            // per-candidate accumulation and enumeration order for ties.
            Parallel.For(0, shifts.Count, new ParallelOptions { MaxDegreeOfParallelism = workers },
                () => new BodyCostWorkspace(cur.Height),
                (i, _, workspace) =>
                {
                    costs[i] = BodyCost(prev, cur, shifts[i], 1, level, rowScale, workspace);
                    return workspace;
                }, _ => { });
        }
        else
        {
            var workspace = new BodyCostWorkspace(cur.Height);
            for (int i = 0; i < shifts.Count; i++)
                costs[i] = BodyCost(prev, cur, shifts[i], 1, level, rowScale, workspace);
        }
        var scored = new List<(int Shift, float Cost)>(shifts.Count);
        for (int i = 0; i < costs.Length; i++)
            if (costs[i] is float cost) scored.Add((shifts[i], cost));
        return scored;
    }

    private sealed class BodyCostWorkspace(int height)
    {
        public float[] Costs { get; } = new float[height];
        public float[] Detail { get; } = new float[height];
        public float[] Sorted { get; } = new float[height];
    }

    public static float? BodyCost(Features prev, Features cur, int shift, int rowStep, float level, int rowScale = 1) =>
        BodyCost(prev, cur, shift, rowStep, level, rowScale, new(cur.Height));

    private static float? BodyCost(Features prev, Features cur, int shift, int rowStep, float level, int rowScale,
        BodyCostWorkspace workspace)
    {
        int height = cur.Height, width = cur.Width;
        int first = Max(0, -shift), last = Min(height, height - shift);
        if (last - first < Max(4, height / 5)) return null;
        var costs = workspace.Costs;
        var detail = workspace.Detail;
        int count = 0;
        for (int row = first; row < last; row += rowStep)
        {
            if (cur.Skips(row) || prev.Skips(row + shift)) continue;
            var c = cur.Values.AsSpan(row * width, width);
            var p = prev.Values.AsSpan((row + shift) * width, width);
            float sum = 0, magnitude = 0;
            for (int column = 0; column < c.Length; column++)
            {
                sum += Abs(c[column] - p[column]);
                magnitude += Abs(c[column]) + Abs(p[column]);
            }
            costs[count] = sum / width;
            detail[count++] = magnitude / (2 * width);
        }
        if (count < 4) return null;
        var sorted = workspace.Sorted.AsSpan(0, count);
        costs.AsSpan(0, count).CopyTo(sorted);
        sorted.Sort();
        float threshold = Max(0.08f * level, sorted[count / 2] * 3);
        int bridge = Max(2, 40 / rowScale);
        var activeCosts = new ArraySegment<float>(costs, 0, count);
        int top = EdgeBand(activeCosts, threshold, bridge, fromEnd: false);
        int bottom = Min(EdgeBand(activeCosts, threshold, bridge, fromEnd: true), count - top);
        int bodyCount = count - bottom - top;
        if (bodyCount < Max(4, count / 3)) return null;
        float bodyDetail = 0, bodyCost = 0;
        for (int i = top; i < count - bottom; i++)
        {
            bodyDetail += detail[i];
            bodyCost += costs[i];
        }
        return bodyDetail / bodyCount >= 0.35f * level ? bodyCost / bodyCount : null;
    }

    public static int PinnedBottomRows(Samples previous, Samples current, PixelRange band, int shift = 0)
    {
        int cap = current.Height * 65 / 100;
        int minimumRun = Max(4, band.Count * 5 / 100);
        int gap = Max(48, current.Height / 12);
        bool Unchanged(int row, int column) => Abs(current.Value(row, column) - previous.Value(row, column)) < UnchangedThreshold;
        // A pinned box sits over columns that scroll above it.
        int topRows = Max(1, current.Height / 3);
        var movesAbove = new bool[current.ColumnCount];
        for (int column = 0; column < movesAbove.Length; column++)
        {
            float sum = 0;
            for (int row = 0; row < topRows; row += 2)
                sum += Abs(current.Value(row, column) - previous.Value(row, column));
            movesAbove[column] = sum / ((topRows + 1) / 2) > UnchangedThreshold;
        }
        // Something pinned is one solid piece: each qualifying row must share columns with the rows below it and
        // those columns must stay put in between. Repeated monospaced text matches itself in short scattered
        // stretches (the same letters a period apart, in the rows that just scrolled in and have nothing to be
        // compared with) and would otherwise add up to most of the frame, losing every step's new rows.
        PixelRange? Continued(PixelRange columns, int row, PixelRange below, int belowRow)
        {
            var shared = new PixelRange(Max(columns.LowerBound, below.LowerBound), Min(columns.UpperBound, below.UpperBound));
            if (shared.Count < minimumRun) return null;
            for (int between = row + 1; between < belowRow; between++)
                for (int column = shared.LowerBound; column < shared.UpperBound; column++)
                    if (!Unchanged(between, column)) return null;
            return shared;
        }
        // Evidence of pinning: the same here, but not what scrolling would have brought from below, nor gone where
        // scrolling would have taken it. Rows that just came in have nothing below to compare; the previous
        // frame's row must then not have moved up by the shift (repeated text matches itself in place a whole
        // number of lines apart).
        bool Stayed(int row, int column, float value, float threshold = 4) => row + shift < current.Height
            ? Abs(value - previous.Value(row + shift, column)) > threshold
            : row < shift || Abs(value - current.Value(row - shift, column)) > threshold;
        // A window's bottom edge (its border, rounded corners, padding below a list) has no detail to qualify
        // below, but stays put across the whole width while almost everything scrolling would bring differs.
        // Plain padding can be nearly the list's own background (Task Manager in dark mode: 23 under rows of 25),
        // so for a plain row any difference counts; a blank row that scrolled into place matches what scrolls.
        // An area selected past the window's bottom adds whatever lies below it, the desktop or another window.
        int edge = 0;
        if (shift > 0)
        {
            for (; edge < cap; edge++)
            {
                int row = current.Height - 1 - edge, still = 0, stayed = 0, faintly = 0;
                float low = 255, high = 0;
                for (int column = band.LowerBound; column < band.UpperBound; column++)
                {
                    float value = current.Value(row, column);
                    low = Min(low, value);
                    high = Max(high, value);
                    if (!Unchanged(row, column)) continue;
                    still++;
                    if (Stayed(row, column, value)) stayed++;
                    if (Stayed(row, column, value, UnchangedThreshold)) faintly++;
                }
                bool differs = (high - low <= 8 ? faintly : stayed) * 4 >= band.Count * 3;
                if (still * 20 < band.Count * 19 || !differs) break;
            }
        }
        int highest = -1, hits = 0;
        PixelRange? pinnedColumns = null; // shared by every qualifying row so far
        for (int offset = 0; offset < cap; offset++)
        {
            int row = current.Height - 1 - offset;
            int start = band.LowerBound, evidence = 0;
            float low = 255, high = 0;
            for (int column = band.LowerBound; column < band.UpperBound; column++)
            {
                float value = current.Value(row, column);
                if (!movesAbove[column] || !Unchanged(row, column))
                {
                    start = column + 1;
                    low = 255;
                    high = 0;
                    evidence = 0;
                    continue;
                }
                low = Min(low, value);
                high = Max(high, value);
                if (shift > 0 && Stayed(row, column, value)) evidence++;
                if (column - start + 1 < minimumRun || high - low <= 24 ||
                    (shift != 0 && evidence < Max(2, minimumRun / 4)))
                    continue;
                int end = column + 1;
                while (end < band.UpperBound && Unchanged(row, end)) end++;
                var stretch = new PixelRange(start, end);
                if (pinnedColumns is { } below)
                {
                    if (Continued(stretch, row, below, current.Height - 1 - highest) is { } shared) stretch = shared;
                    // A stray match below a box shouldn't hide the box: start over from this one.
                    else if (hits < 3) hits = 0;
                    else
                    {
                        start = end + 1;
                        low = 255;
                        high = 0;
                        evidence = 0;
                        column = end;
                        continue;
                    }
                }
                highest = offset;
                hits++;
                pinnedColumns = stretch;
                break;
            }
            if (offset - Max(highest, 0) > gap) break;
        }
        int edgeRows = edge > 0 ? edge + 4 : 0;
        if (highest < 0 || hits < 3 || pinnedColumns is not { } columns) return edgeRows;
        int paddingLimit = Min(cap, highest + 1 + Max(48, current.Height / 8));
        while (highest + 1 < paddingLimit)
        {
            int column = columns.LowerBound;
            while (column < columns.UpperBound && Unchanged(current.Height - 2 - highest, column)) column++;
            if (column < columns.UpperBound) break;
            highest++;
        }
        return Max(edgeRows, Min(cap, highest + 1 + 4));
    }
}
