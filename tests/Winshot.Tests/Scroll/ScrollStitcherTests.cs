using PixelRange = Winshot.ScrollFrameMatcher.PixelRange;

namespace Winshot.Tests;

public sealed class ScrollStitcherTests
{
    private const int Width = 360, Height = 300;
    private static readonly int[] Positions = [0, 37, 90, 151, 230, 300, 372];

    private static void DrawPage(ScrollTestBitmap bitmap, int scroll, int height, PixelRange? columns = null)
    {
        var area = columns ?? new PixelRange(0, Width);
        const int rowHeight = 22;
        for (int row = Math.Max(0, scroll / rowHeight - 1); row <= (scroll + height) / rowHeight + 1; row++)
        {
            ulong seed = unchecked((ulong)row * 6364136223846793005UL + 1442695040888963407UL);
            int y = row * rowHeight - scroll;
            int x = area.LowerBound + 10 + ScrollTestBitmap.Next(ref seed) % 18;
            while (x < area.UpperBound - 24)
            {
                int w = 8 + ScrollTestBitmap.Next(ref seed) % 36;
                bitmap.Fill(x, y + 5, Math.Min(w, area.UpperBound - 10 - x), 10, (ScrollTestBitmap.Next(ref seed) % 70) / 255.0);
                x += w + 5 + ScrollTestBitmap.Next(ref seed) % 9;
            }
        }
    }

    private static BitmapSource Image(int height, Action<ScrollTestBitmap> draw)
    {
        var bitmap = new ScrollTestBitmap(Width, height);
        draw(bitmap);
        return bitmap.MakeImage();
    }

    private static BitmapSource Stitch(int[] positions, Action<ScrollTestBitmap, int> frame, bool handlesPinnedContent = true)
    {
        var stitcher = new ScrollStitcher(Image(Height, bitmap => frame(bitmap, positions[0])), handlesPinnedContent);
        foreach (int position in positions.Skip(1))
            stitcher.Add(Image(Height, bitmap => frame(bitmap, position)));
        return stitcher.Finish();
    }

    private static byte[] Pixels(BitmapSource image, PixelRange rows, PixelRange? columns = null)
    {
        var pixels = BitmapUtil.GetBgraPixels(image, out int stride);
        var area = columns ?? new PixelRange(0, image.PixelWidth);
        var edge = new byte[rows.Count * area.Count * 3];
        int i = 0;
        for (int y = rows.LowerBound; y < rows.UpperBound; y++)
            for (int x = area.LowerBound; x < area.UpperBound; x++, i += 3)
                pixels.AsSpan(y * stride + x * 4, 3).CopyTo(edge.AsSpan(i));
        return edge;
    }

    private static void AssertSameRows(BitmapSource actual, BitmapSource expected, PixelRange rows, PixelRange? columns = null)
    {
        var a = Pixels(actual, rows, columns);
        var b = Pixels(expected, rows, columns);
        int length = (columns?.Count ?? actual.PixelWidth) * 3;
        var differing = new List<int>();
        for (int row = 0; row < rows.Count; row++)
            if (!a.AsSpan(row * length, length).SequenceEqual(b.AsSpan(row * length, length)))
                differing.Add(rows.LowerBound + row);
        Assert.True(differing.Count == 0,
            $"{differing.Count} rows differ, first at {differing.FirstOrDefault(-1)}, last at {differing.LastOrDefault(-1)}");
    }

    [Fact]
    public void PlainPageStitchesPixelExact()
    {
        var stitched = Stitch(Positions, (bitmap, scroll) => DrawPage(bitmap, scroll, Height));
        int total = Height + Positions[^1];
        Assert.Equal(total, stitched.PixelHeight);
        var expected = Image(total, bitmap => DrawPage(bitmap, 0, total));
        AssertSameRows(stitched, expected, new(0, total));
    }

    [Fact]
    public void ScrollingBackUpAddsNothingTwice()
    {
        int[] path = [0, 80, 160, 100, 40, 120, 200, 280];
        var stitched = Stitch(path, (bitmap, scroll) => DrawPage(bitmap, scroll, Height));
        int total = Height + 280;
        Assert.Equal(total, stitched.PixelHeight);
        var expected = Image(total, bitmap => DrawPage(bitmap, 0, total));
        AssertSameRows(stitched, expected, new(0, total));
    }

    [Fact]
    public void TranslucentNavbarAppearsOnce()
    {
        const int navbar = 40;
        var stitched = Stitch(Positions, (bitmap, scroll) =>
        {
            DrawPage(bitmap, scroll, Height);
            bitmap.Fill(new Rect(0, 0, Width, navbar), 0.08, 0.08, 0.16, 0.6);
        });
        int total = Height + Positions[^1];
        Assert.Equal(total, stitched.PixelHeight);
        var expected = Image(total, bitmap => DrawPage(bitmap, 0, total));
        AssertSameRows(stitched, expected, new(navbar, total));
    }

    [Fact]
    public void FixedSidebarsAppearOnceAndTheFeedIsExact()
    {
        var feed = new PixelRange(90, 270);
        var stitched = Stitch(Positions, (bitmap, scroll) =>
        {
            DrawPage(bitmap, scroll, Height, feed);
            DrawPage(bitmap, 0, Height, new(0, 80));
            DrawPage(bitmap, 0, Height, new(280, 360));
        });
        int total = Height + Positions[^1];
        Assert.Equal(total, stitched.PixelHeight);
        var expected = Image(total, bitmap => DrawPage(bitmap, 0, total, feed));
        AssertSameRows(stitched, expected, new(0, total), feed);
        byte[] below = Pixels(stitched, new(Height, total), new(0, 60));
        Assert.Single(below.Where((_, i) => i % 3 == 0).Distinct());
    }

    [Fact]
    public void StickyContentsWithAMovingHighlightAppearsOnce()
    {
        var feed = new PixelRange(100, 340);
        var toc = new PixelRange(0, 90);
        const int tocRows = 130, header = 50;
        int[] path = [0, 30, 64, 101, 140, 182, 226, 262, 300, 341, 380, 420];
        void Contents(ScrollTestBitmap bitmap, int scroll)
        {
            int top = Math.Max(0, header - scroll);
            bitmap.Clipped(new Rect(toc.LowerBound, top, toc.Count, tocRows), () =>
            {
                int item = Math.Min(4, scroll / 90);
                bitmap.Fill(new Rect(toc.LowerBound, top + item * 22 + 2, toc.Count, 18), 0.75, 0.85, 1);
                DrawPage(bitmap, -top, tocRows + header, toc);
            });
        }
        var stitched = Stitch(path, (bitmap, scroll) =>
        {
            DrawPage(bitmap, scroll, Height, feed);
            Contents(bitmap, scroll);
        });
        int total = Height + path[^1];
        Assert.Equal(total, stitched.PixelHeight);
        var expected = Image(total, bitmap => DrawPage(bitmap, 0, total, feed));
        AssertSameRows(stitched, expected, new(0, total), feed);
        var first = Image(Height, bitmap => Contents(bitmap, 0));
        AssertSameRows(stitched, first, new(0, header + tocRows), toc);
        byte[] below = Pixels(stitched, new(Height, total), toc);
        Assert.Single(below.Where((_, i) => i % 3 == 0).Distinct());
    }

    [Fact]
    public void FloatingBottomBoxAppearsOnceAtTheEnd()
    {
        void Box(ScrollTestBitmap bitmap, int bottom)
        {
            bitmap.Fill(10, bottom - 70, 170, 56, 0.15);
            bitmap.Fill(22, bottom - 58, 110, 9, 0.95);
            bitmap.Fill(22, bottom - 38, 40, 14, 0.95);
        }
        var stitched = Stitch(Positions, (bitmap, scroll) =>
        {
            DrawPage(bitmap, scroll, Height);
            Box(bitmap, Height);
        });
        int total = Height + Positions[^1];
        Assert.Equal(total, stitched.PixelHeight);
        var expected = Image(total, bitmap =>
        {
            DrawPage(bitmap, 0, total);
            Box(bitmap, total);
        });
        AssertSameRows(stitched, expected, new(0, total));
    }

    [Fact]
    public void PlayingVideoIsPastedFromOneFrame()
    {
        const int videoTop = 330;
        var videoColumns = new PixelRange(60, 300);
        int[] path = [0, 40, 85, 130, 170, 215, 260, 300];
        var stitched = Stitch(path, (bitmap, scroll) =>
        {
            DrawPage(bitmap, scroll, Height);
            bitmap.Video(videoTop - scroll, 120, videoColumns, scroll);
        });
        var rows = new PixelRange(videoTop + 8, videoTop + 112);
        var columns = new PixelRange(videoColumns.LowerBound + 8, videoColumns.UpperBound - 8);
        var got = Pixels(stitched, rows, columns);
        int total = Height + path[^1];
        var moments = path.Where(position =>
        {
            var expected = Image(total, bitmap =>
            {
                DrawPage(bitmap, 0, total);
                bitmap.Video(videoTop, 120, videoColumns, position);
            });
            return Pixels(expected, rows, columns).AsSpan().SequenceEqual(got);
        });
        Assert.Single(moments);
        var expectedPage = Image(total, bitmap => DrawPage(bitmap, 0, total));
        AssertSameRows(stitched, expectedPage, new(0, videoTop - 20));
        AssertSameRows(stitched, expectedPage, new(videoTop + 140, total));
    }

    [Fact]
    public void ABoxThatSlidesInAfterTheStartAppearsOnlyAtTheEnd()
    {
        void Box(ScrollTestBitmap bitmap, int rise)
        {
            int top = Height - rise;
            bitmap.Fill(160, top, 190, 90, 0.12);
            bitmap.Fill(172, top + 14, 150, 9, 0.95);
            bitmap.Fill(172, top + 34, 120, 9, 0.95);
            bitmap.Fill(172, top + 60, 60, 16, 0.95);
        }
        int[] path = [0, 30, 62, 95, 128, 160, 195, 230, 262, 300, 333, 370];
        int[] rises = [0, 25, 50, 75, 100, 100, 100, 100, 100, 100, 100, 100];
        var stitcher = new ScrollStitcher(Image(Height, bitmap => DrawPage(bitmap, 0, Height)));
        foreach (var (position, rise) in path.Zip(rises).Skip(1))
            stitcher.Add(Image(Height, bitmap =>
            {
                DrawPage(bitmap, position, Height);
                Box(bitmap, rise);
            }));
        var stitched = stitcher.Finish();
        int total = Height + path[^1];
        Assert.Equal(total, stitched.PixelHeight);
        var expected = Image(total, bitmap => DrawPage(bitmap, 0, total));
        AssertSameRows(stitched, expected, new(0, total - 100), new(150, 360));
    }

    [Fact]
    public void ThePointerInTheAppendedRowsIsReplacedFromALaterFrame()
    {
        const int panel = 70;
        var pointer = new Rect(230, Height - panel - 30, 20, 26);
        void Box(ScrollTestBitmap bitmap)
        {
            bitmap.Fill(0, Height - panel, Width, panel, 0.15);
            bitmap.Fill(22, Height - panel + 14, 110, 9, 0.95);
            bitmap.Fill(22, Height - panel + 34, 40, 14, 0.95);
        }
        void Arrow(ScrollTestBitmap bitmap, bool hand = false)
        {
            bitmap.Fill(hand ? Rect.Inflate(pointer, -3, 0) : pointer, 0);
            bitmap.Fill(Rect.Inflate(pointer, hand ? -6 : -4, hand ? -8 : -5), 1);
        }
        int[] path = [0, 40, 84, 126, 170, 212, 256, 300, 342, 386];
        var stitcher = new ScrollStitcher(Image(Height, bitmap =>
        {
            DrawPage(bitmap, 0, Height);
            Box(bitmap);
            Arrow(bitmap);
        }));
        for (int index = 1; index < path.Length; index++)
            stitcher.Add(Image(Height, bitmap =>
            {
                DrawPage(bitmap, path[index], Height);
                Box(bitmap);
                Arrow(bitmap, hand: index % 2 == 1);
            }), pointer: Rect.Inflate(pointer, 6, 6));
        var stitched = stitcher.Finish();
        int total = Height + path[^1];
        Assert.Equal(total, stitched.PixelHeight);
        var expected = Image(total, bitmap => DrawPage(bitmap, 0, total));
        int lastStrips = path[^1] - path[^3];
        AssertSameRows(stitched, expected, new(0, total - panel - lastStrips));
    }

    [Fact]
    public void APointerOverAFixedSidebarIsLeftAlone()
    {
        var feed = new PixelRange(90, 270);
        var pointer = new Rect(30, Height - 40, 20, 26);
        var stitcher = new ScrollStitcher(Image(Height, bitmap =>
        {
            DrawPage(bitmap, 0, Height, feed);
            DrawPage(bitmap, 0, Height, new(0, 80));
        }));
        foreach (int position in Positions.Skip(1))
            stitcher.Add(Image(Height, bitmap =>
            {
                DrawPage(bitmap, position, Height, feed);
                DrawPage(bitmap, 0, Height, new(0, 80));
                bitmap.Fill(pointer, 0);
            }), pointer: Rect.Inflate(pointer, 6, 6));
        var stitched = stitcher.Finish();
        int total = Height + Positions[^1];
        Assert.Equal(total, stitched.PixelHeight);
        var expected = Image(total, bitmap => DrawPage(bitmap, 0, total, feed));
        AssertSameRows(stitched, expected, new(0, total), feed);
    }

    [Fact]
    public void ATallPanelUnderANavbarLeavingFewRowsDoesNotCrash()
    {
        const int navbar = 40, panel = 196;
        void Chrome(ScrollTestBitmap bitmap)
        {
            bitmap.Fill(new Rect(0, 0, Width, navbar), 0.08, 0.08, 0.16, 0.6);
            bitmap.Fill(0, Height - panel, Width, panel, 0.15);
            bitmap.Fill(22, Height - panel + 20, 160, 10, 0.95);
            bitmap.Fill(22, Height - panel + 60, 90, 14, 0.95);
        }
        var pointer = new Rect(200, navbar + 20, 20, 26);
        int[] path = [0, 20, 44, 66, 90, 112, 136, 160, 182, 206, 230];
        BitmapSource Frame(int scroll) => Image(Height, bitmap =>
        {
            DrawPage(bitmap, scroll, Height);
            Chrome(bitmap);
        });
        var stitcher = new ScrollStitcher(Frame(0));
        foreach (int position in path.Skip(1))
            stitcher.Add(Frame(position), pointer);
        Assert.True(stitcher.Finish().PixelHeight >= Height);
    }

    [Fact]
    public void DerivedRowRangesCollapseInsteadOfTrapping()
    {
        Assert.Equal(new PixelRange(640, 640), ScrollStitcher.ClampedRange(640, 460));
        Assert.Equal(new PixelRange(10, 40), ScrollStitcher.ClampedRange(10, 40));
        Assert.Equal(new ScrollStitcher.ClosedRows(640, 640), ScrollStitcher.ClampedRows(640, 460));
        Assert.Equal(new ScrollStitcher.ClosedRows(10, 40), ScrollStitcher.ClampedRows(10, 40));
    }

    [Fact]
    public void TheMousePointerIsNotPastedDownTheImage()
    {
        var pointer = new Rect(170, 140, 20, 26);
        int[] path = [0, 30, 62, 95, 128, 160, 195, 230, 262, 300];
        var stitcher = new ScrollStitcher(Image(Height, bitmap => DrawPage(bitmap, 0, Height)));
        foreach (int position in path.Skip(1))
            stitcher.Add(Image(Height, bitmap =>
            {
                DrawPage(bitmap, position, Height);
                bitmap.Fill(pointer, 0);
                bitmap.Fill(Rect.Inflate(pointer, -4, -5), 1);
            }), pointer: Rect.Inflate(pointer, 6, 6));
        var stitched = stitcher.Finish();
        int total = Height + path[^1];
        Assert.Equal(total, stitched.PixelHeight);
        var expected = Image(total, bitmap => DrawPage(bitmap, 0, total));
        AssertSameRows(stitched, expected, new(0, total));
    }

    [Fact]
    public void WithPinnedHandlingOffFramesAreStitchedAsCaptured()
    {
        var stitched = Stitch([0, 120], (bitmap, scroll) =>
        {
            DrawPage(bitmap, scroll, Height);
            bitmap.Fill(0, Height - 40, Width, 40, 0.15);
            bitmap.Fill(20, Height - 26, 100, 10, 0.95);
        }, handlesPinnedContent: false);
        Assert.Equal(Height + 120, stitched.PixelHeight);
    }

    [Fact]
    public void HorizontalScrollStitchesPixelExact()
    {
        BitmapSource Frame(int scroll, int length)
        {
            var bitmap = Image(length, canvas => DrawPage(canvas, scroll, length));
            var bytes = BitmapUtil.GetBgraPixels(bitmap, out int stride);
            var transposed = new byte[bytes.Length];
            for (int y = 0; y < length; y++)
                for (int x = 0; x < Width; x++)
                    bytes.AsSpan(y * stride + x * 4, 4).CopyTo(transposed.AsSpan((x * length + y) * 4));
            return BitmapUtil.FromBgraPixels(transposed, length, Width);
        }
        var stitcher = new ScrollStitcher(Frame(0, Height), horizontal: true);
        foreach (int position in Positions.Skip(1))
            stitcher.Add(Frame(position, Height));
        int total = Height + Positions[^1];
        var final = stitcher.Finish();
        Assert.Equal(total, final.PixelWidth);
        Assert.Equal(Width, final.PixelHeight);
        AssertSameRows(final, Frame(0, total), new(0, Width));
    }
}
