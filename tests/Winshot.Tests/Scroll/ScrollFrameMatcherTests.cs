using PixelRange = Winshot.ScrollFrameMatcher.PixelRange;
using Samples = Winshot.ScrollFrameMatcher.Samples;
using MatchResult = Winshot.ScrollFrameMatcher.MatchResult;

namespace Winshot.Tests;

public sealed class ScrollFrameMatcherTests
{
    private const int Width = 400, Height = 320;

    private static void DrawPage(ScrollTestBitmap bitmap, int scroll, int rowHeight = 24, bool sparse = false,
        bool repetitive = false, PixelRange? columns = null)
    {
        var area = columns ?? new PixelRange(0, Width);
        int first = Math.Max(0, scroll / rowHeight - 1), last = (scroll + Height) / rowHeight + 1;
        for (int row = first; row <= last; row++)
        {
            if (sparse && row % 4 != 0) continue;
            ulong seed = unchecked((ulong)(repetitive ? 7 : row) * 6364136223846793005UL + 1442695040888963407UL);
            int y = row * rowHeight - scroll;
            int x = area.LowerBound + 12 + (repetitive ? 0 : ScrollTestBitmap.Next(ref seed) % 20);
            while (x < area.UpperBound - 30)
            {
                int w = 10 + ScrollTestBitmap.Next(ref seed) % 40;
                bitmap.Fill(x, y + 6, Math.Min(w, area.UpperBound - 12 - x), 11, (ScrollTestBitmap.Next(ref seed) % 60) / 255.0);
                x += w + 6 + ScrollTestBitmap.Next(ref seed) % 10;
            }
            if (repetitive) bitmap.Fill(area.UpperBound - 28, y + 6, 4 + row % 16, 11, 0.1);
        }
    }

    private static Samples Frame(Action<ScrollTestBitmap> draw)
    {
        var bitmap = new ScrollTestBitmap(Width, Height);
        draw(bitmap);
        return Assert.IsType<Samples>(ScrollFrameMatcher.SamplesOf(bitmap.MakeImage()));
    }

    private static MatchResult? Match(int from, int to, Action<ScrollTestBitmap, int> draw, int hint = 0) =>
        ScrollFrameMatcher.Match(Frame(bitmap => draw(bitmap, from)), Frame(bitmap => draw(bitmap, to)), hint);

    [Theory]
    [InlineData(7)]
    [InlineData(40)]
    [InlineData(121)]
    [InlineData(200)]
    [InlineData(-60)]
    public void PlainScrollIsMeasuredExactly(int shift)
    {
        var result = Assert.IsType<MatchResult>(Match(300, 300 + shift, (bitmap, scroll) => DrawPage(bitmap, scroll)));
        Assert.Equal(shift, result.Shift);
        Assert.Empty(result.FixedSides);
    }

    [Fact]
    public void IdenticalFramesMeanNoScroll() =>
        Assert.Equal(0, Match(500, 500, (bitmap, scroll) => DrawPage(bitmap, scroll))?.Shift);

    [Fact]
    public void UnrelatedFramesAreNotMatched()
    {
        var page = Frame(bitmap => DrawPage(bitmap, 100));
        var other = Frame(bitmap => DrawPage(bitmap, 0, repetitive: true));
        Assert.Null(ScrollFrameMatcher.Match(page, other));
    }

    [Fact]
    public void TranslucentNavbarDoesNotHideTheScroll()
    {
        var result = Match(400, 460, (bitmap, scroll) =>
        {
            DrawPage(bitmap, scroll);
            bitmap.Fill(new Rect(0, 0, Width, 48), 0.1, 0.1, 0.2, 0.55);
            bitmap.Fill(20, 18, 70, 12, 1);
        });
        Assert.Equal(60, result?.Shift);
    }

    [Fact]
    public void FixedSidebarsAreReportedAndIgnored()
    {
        var result = Assert.IsType<MatchResult>(Match(200, 290, (bitmap, scroll) =>
        {
            DrawPage(bitmap, scroll, columns: new(100, 300));
            DrawPage(bitmap, 0, columns: new(0, 90));
            DrawPage(bitmap, 1000, columns: new(310, 400));
        }));
        Assert.Equal(90, result.Shift);
        var sides = result.FixedSides;
        Assert.Equal(2, sides.Count);
        Assert.True(sides[0].LowerBound <= 14);
        Assert.InRange(sides[0].UpperBound, 70, 112);
        Assert.InRange(sides[^1].LowerBound, 300, 330);
        Assert.True(sides[^1].UpperBound >= 386);
    }

    [Fact]
    public void ASlowerSidebarIsReportedAndDoesNotGarble()
    {
        var result = Assert.IsType<MatchResult>(Match(300, 360, (bitmap, scroll) =>
        {
            DrawPage(bitmap, scroll, columns: new(0, 280));
            DrawPage(bitmap, 1000 + scroll / 3, columns: new(290, 400));
        }));
        Assert.Equal(60, result.Shift);
        Assert.Contains(result.FixedSides, side => side.LowerBound <= 305 && side.UpperBound >= 380);
        Assert.DoesNotContain(result.FixedSides, side => side.LowerBound < 250);
    }

    [Fact]
    public void AWideSidePanelMovingAtItsOwnRateDoesNotFailTheMatch()
    {
        var result = Assert.IsType<MatchResult>(Match(100, 244, (bitmap, scroll) =>
        {
            DrawPage(bitmap, scroll, columns: new(170, 400));
            DrawPage(bitmap, 500 + scroll / 6, columns: new(0, 160));
        }));
        Assert.Equal(144, result.Shift);
        Assert.Contains(result.FixedSides, side => side.LowerBound <= 20);
        Assert.Contains(result.FixedSides, side => side.UpperBound >= 140);
        Assert.DoesNotContain(result.FixedSides, side => side.UpperBound > 185);
    }

    [Fact]
    public void FixedGradientBackgroundCancelsOut()
    {
        var result = Match(600, 680, (bitmap, scroll) =>
        {
            for (int y = 0; y < Height; y++)
            {
                double t = (y + 0.5) / Height;
                bitmap.Fill(new Rect(0, y, Width, 1), 0.12 + 0.57 * t, 0.24 + 0.18 * t, 0.45 + 0.25 * t);
            }
            DrawPage(bitmap, scroll, sparse: true);
        });
        Assert.Equal(80, result?.Shift);
    }

    [Fact]
    public void RepetitiveRowsStillAlignExactly() =>
        Assert.Equal(45, Match(240, 285, (bitmap, scroll) => DrawPage(bitmap, scroll, repetitive: true), hint: 40)?.Shift);

    [Fact]
    public void PlayingVideoDoesNotPullTheShiftAndIsReported()
    {
        var result = Assert.IsType<MatchResult>(Match(300, 352, (bitmap, scroll) =>
        {
            DrawPage(bitmap, scroll);
            bitmap.Video(400 - scroll, 160, new(60, 340), scroll);
        }));
        Assert.Equal(52, result.Shift);
        Assert.True(Assert.Single(result.DynamicRects).Contains(new Rect(110, 56, 180, 140)));
    }

    [Fact]
    public void AStillPageReportsNoDynamicRegion() =>
        Assert.Empty(Assert.IsType<MatchResult>(Match(300, 352, (bitmap, scroll) => DrawPage(bitmap, scroll))).DynamicRects);

    [Fact]
    public void FloatingBottomBoxIsHeldBack()
    {
        var result = Assert.IsType<MatchResult>(Match(300, 370, (bitmap, scroll) =>
        {
            DrawPage(bitmap, scroll);
            bitmap.Fill(10, 250, 180, 60, 0.15);
            bitmap.Fill(24, 262, 120, 10, 0.95);
            bitmap.Fill(24, 284, 40, 14, 0.95);
        }));
        Assert.Equal(70, result.Shift);
        Assert.InRange(result.StaticBottomRows, 70, Height * 65 / 100);
    }

    [Fact]
    public void AStickySidebarIsNotMistakenForAPinnedBanner()
    {
        var result = Match(300, 370, (bitmap, scroll) =>
        {
            DrawPage(bitmap, scroll, columns: new(0, 300));
            DrawPage(bitmap, 0, columns: new(310, 400));
        });
        Assert.Equal(70, result?.Shift);
        Assert.Equal(0, result?.StaticBottomRows);
    }

    [Fact]
    public void AFlatGraphicAfterASmallScrollIsNotPinned()
    {
        var result = Assert.IsType<MatchResult>(Match(300, 312, (bitmap, scroll) =>
        {
            DrawPage(bitmap, scroll);
            int top = 500 - scroll;
            bitmap.Fill(new Rect(20, top, 360, 300), 0.45, 0.3, 0.85);
            int[] positions = [40, 120, 200, 280];
            for (int i = 0; i < positions.Length; i++)
                bitmap.Fill(new Rect(positions[i], top + 30 + i * 50, 60, 70), 0.75, 0.65, 1);
        }));
        Assert.Equal(12, result.Shift);
        Assert.True(result.StaticBottomRows <= 32);
    }

    [Fact]
    public void LettersRepeatingInTheSameColumnsAreNotAPinnedBanner()
    {
        // Monospaced text often has the same marks in the same columns line after line (descenders, an indent).
        // The rows a large step brings in match the previous frame in place there: the text repeats, nothing is
        // pinned. Holding those rows back would cut every step short.
        var result = Assert.IsType<MatchResult>(Match(240, 408, (bitmap, scroll) =>
        {
            DrawPage(bitmap, scroll);
            for (int line = scroll / 24 - 1; line <= (scroll + Height) / 24 + 1; line++)
                foreach (int x in (int[])[60, 140, 260])
                    bitmap.Fill(x, line * 24 - scroll + 18, 6, 4, 0.2);
        }));
        Assert.Equal(168, result.Shift);
        Assert.True(result.StaticBottomRows <= 16, $"{result.StaticBottomRows} rows held back");
    }

    [Fact]
    public void RepeatingLinesAreReadForwardWhileAutoScrolling()
    {
        // Lines repeating every 96 rows fit 0+74, -22 and 170 equally after a 170-row step. Auto-scroll only moves
        // forward, so a backward reading would add nothing, step after step.
        var page = Frame(bitmap => DrawRepeating(bitmap, 1000));
        var next = Frame(bitmap => DrawRepeating(bitmap, 1170));
        var result = Assert.IsType<MatchResult>(ScrollFrameMatcher.Match(page, next, forward: true));
        Assert.True(result.Shift > 0, $"read as {result.Shift}");
        Assert.Equal(0, ((result.Shift - 170) % 96 + 96) % 96);
    }

    [Theory]
    [InlineData(90)]
    [InlineData(94)]
    [InlineData(130)]
    public void TheCoarseSearchFindsStepsBetweenWholeBlocks(int step)
    {
        // Rows with sharp detail (text) that repeat every 42 rows, plus a little that differs: a process list
        // sorted by name. Compared in blocks of four rows, a step of 90 lines the blocks up half a block off, while
        // 48 and 132 (a row less or more) line up exactly and match all but the small differences. The real step
        // must still be among the candidates.
        const int width = 40, height = 320;
        float Value(int row, int column)
        {
            ulong repeated = unchecked((ulong)(((row % 42) + 42) % 42 * 97 + column) * 6364136223846793005UL + 1442695040888963407UL);
            ulong unique = unchecked((ulong)(row * 131 + column) * 2862933555777941757UL + 3037000493UL);
            return ScrollTestBitmap.Next(ref repeated) % 60 + ScrollTestBitmap.Next(ref unique) % 8;
        }
        ScrollFrameMatcher.Features Features(int scroll)
        {
            var values = new float[width * height];
            for (int row = 0; row < height; row++)
                for (int column = 0; column < width; column++)
                    values[row * width + column] = Value(scroll + row, column);
            return new(width, height, values);
        }
        var candidates = ScrollFrameMatcher.CoarseCandidates(Features(1000), Features(1000 + step), height * 4 / 5, height / 2, 30);
        Assert.Contains(candidates, candidate => Math.Abs(candidate - step) <= 4);
    }

    [Fact]
    public void AValueChangingAtTheEndOfAListIsNotAStep()
    {
        // A capture started at the end of a process list: nothing scrolls, but one row's CPU value changes. Only the
        // CPU column changes, where every row reads "0%", and a shift several rows long matches that column on all
        // its rows while leaving out the changed one at the bottom.
        void List(ScrollTestBitmap bitmap, bool busy)
        {
            bitmap.Fill(0, 0, Width, Height, 25 / 255.0);
            bitmap.Fill(10, 14, 120, 12, 0.8);
            bitmap.Fill(300, 14, 60, 12, 0.6);
            for (int row = 0; row < 8; row++)
            {
                int y = 50 + row * 28;
                bool last = row == 7;
                bitmap.Fill(12, y + 8, 12, 12, 0.8);
                bitmap.Fill(34, y + 9, last ? 150 : 110, 10, 0.75);
                bitmap.Fill(250, y + 9, 6, 10, 0.85);
                bitmap.Fill(258, y + 9, 8, 10, 0.85);
                if (row == 6 && busy) bitmap.Fill(240, y + 9, 26, 10, 0.6);
                bitmap.Fill(300, y + 9, last ? 40 : 24, 10, 0.85);
            }
            bitmap.Fill(10, Height - 34, Width - 20, 2, 0.55);
        }
        var before = Frame(bitmap => List(bitmap, busy: true));
        var after = Frame(bitmap => List(bitmap, busy: false));
        Assert.Equal(0, ScrollFrameMatcher.Match(before, after, forward: true)?.Shift);
    }

    private static void DrawRepeating(ScrollTestBitmap bitmap, int scroll)
    {
        // Four different lines over and over.
        for (int line = scroll / 24 - 1; line <= (scroll + Height) / 24 + 1; line++)
        {
            ulong seed = unchecked((ulong)(((line % 4) + 4) % 4 + 11) * 6364136223846793005UL + 1442695040888963407UL);
            int y = line * 24 - scroll;
            for (int x = 12 + ScrollTestBitmap.Next(ref seed) % 20; x < Width - 30; x += 16 + ScrollTestBitmap.Next(ref seed) % 30)
                bitmap.Fill(x, y + 6, 10 + ScrollTestBitmap.Next(ref seed) % 30, 11, (ScrollTestBitmap.Next(ref seed) % 60) / 255.0);
        }
    }

    [Fact]
    public void APageWithoutPinnedContentHoldsNothingBack() =>
        Assert.Equal(0, Match(300, 370, (bitmap, scroll) => DrawPage(bitmap, scroll))?.StaticBottomRows);

    [Fact]
    public void FullWidthBannerWithPlainPaddingIsHeldBack()
    {
        var result = Assert.IsType<MatchResult>(Match(300, 350, (bitmap, scroll) =>
        {
            DrawPage(bitmap, scroll);
            bitmap.Fill(0, 250, Width, 70, 0.13);
            bitmap.Fill(30, 290, 200, 10, 1);
        }));
        Assert.Equal(50, result.Shift);
        Assert.True(result.StaticBottomRows >= 70);
    }
}
