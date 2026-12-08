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

    private static BitmapSource Stitch(int[] positions, Action<ScrollTestBitmap, int> frame, bool handlesPinnedContent = true,
        bool forward = false)
    {
        var stitcher = new ScrollStitcher(Image(Height, bitmap => frame(bitmap, positions[0])), handlesPinnedContent);
        foreach (int position in positions.Skip(1))
            stitcher.Add(Image(Height, bitmap => frame(bitmap, position)), forward: forward);
        return stitcher.Finish();
    }

    /// <summary>
    /// The same sentence over and over in a monospaced font, wrapped every 44 characters: it repeats every three
    /// lines, and the same letters often sit in the same columns of different lines.
    /// </summary>
    private static readonly string[] RepeatedLines = WrapRepeatedText(400, 51);

    private static string[] WrapRepeatedText(int count, int columns)
    {
        string[] words = "asd asdddasdasdas dasd asf sdg asd fgdfsg dfsg dfsg dfg dergsdasd".Split(' ');
        var lines = new List<string>();
        int next = 0;
        while (lines.Count < count)
        {
            string line = words[next++ % words.Length];
            while (line.Length + 1 + words[next % words.Length].Length <= columns)
                line += " " + words[next++ % words.Length];
            lines.Add(line);
        }
        return [.. lines];
    }

    private static void DrawRepeatedText(ScrollTestBitmap bitmap, int scroll, int height, int introLines = 0)
    {
        const int lineHeight = 24, cell = 6;
        for (int line = Math.Max(0, scroll / lineHeight - 1); line <= (scroll + height) / lineHeight + 1; line++)
        {
            int y = line * lineHeight - scroll;
            if (line < introLines)
            {
                // Lines that don't repeat, so the first steps show how far each step scrolls.
                ulong seed = unchecked((ulong)line * 6364136223846793005UL + 1442695040888963407UL);
                for (int x = 12 + ScrollTestBitmap.Next(ref seed) % 18; x < Width - 40; x += 10 + ScrollTestBitmap.Next(ref seed) % 30)
                    bitmap.Fill(x, y + 6, 6 + ScrollTestBitmap.Next(ref seed) % 20, 12, (ScrollTestBitmap.Next(ref seed) % 70) / 255.0);
                continue;
            }
            string text = RepeatedLines[line - introLines];
            for (int column = 0; column < text.Length; column++)
            {
                char letter = text[column];
                if (letter == ' ') continue;
                int top = letter is 'd' or 'f' ? 4 : 9, bottom = letter == 'g' ? 22 : 18;
                bitmap.Fill(12 + column * cell, y + top, cell - 2, bottom - top, letter switch { 'a' => 0.1, 's' => 0.25, 'd' => 0.05, _ => 0.4 });
            }
        }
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
    public void AWindowsBottomBorderAppearsOnceAtTheEnd()
    {
        // A capture of a whole window ends in the window's plain border line. It has no detail to look pinned,
        // but it must not be stitched in under every step.
        void Border(ScrollTestBitmap bitmap, int bottom) => bitmap.Fill(0, bottom - 2, Width, 2, 0.63);
        var stitched = Stitch(Positions, (bitmap, scroll) =>
        {
            DrawPage(bitmap, scroll, Height);
            Border(bitmap, Height);
        }, forward: true);
        int total = Height + Positions[^1];
        Assert.Equal(total, stitched.PixelHeight);
        var expected = Image(total, bitmap =>
        {
            DrawPage(bitmap, 0, total);
            Border(bitmap, total);
        });
        AssertSameRows(stitched, expected, new(0, total));
    }

    [Fact]
    public void ADarkWindowsBottomEdgeAppearsOnceAtTheEnd()
    {
        // Task Manager at 100% in dark mode: below the list, a few rows of padding nearly the list's own colour,
        // a line, more padding and the border. Each step must stop above all of it, not stitch a slice of the
        // padding in across the rows every step.
        const double background = 25 / 255.0;
        void Edge(ScrollTestBitmap bitmap, int bottom)
        {
            bitmap.Fill(0, bottom - 14, Width, 14, 23 / 255.0);
            bitmap.Fill(0, bottom - 10, Width, 2, 149 / 255.0);
            bitmap.Fill(0, bottom - 1, Width, 1, 0.45);
        }
        void Page(ScrollTestBitmap bitmap, int scroll, int height)
        {
            bitmap.Fill(0, 0, Width, height, background);
            for (int row = Math.Max(0, scroll / 28 - 1); row <= (scroll + height) / 28 + 1; row++)
            {
                ulong seed = unchecked((ulong)row * 6364136223846793005UL + 1442695040888963407UL);
                int y = row * 28 - scroll;
                for (int x = 12 + ScrollTestBitmap.Next(ref seed) % 18; x < Width - 30; x += 12 + ScrollTestBitmap.Next(ref seed) % 30)
                    bitmap.Fill(x, y + 9, 6 + ScrollTestBitmap.Next(ref seed) % 20, 10, (120 + ScrollTestBitmap.Next(ref seed) % 130) / 255.0);
            }
        }
        int[] path = Enumerable.Range(0, 9).Select(i => i * 30).ToArray();
        var stitched = Stitch(path, (bitmap, scroll) =>
        {
            Page(bitmap, scroll, Height);
            Edge(bitmap, Height);
        }, forward: true);
        int total = Height + path[^1];
        Assert.Equal(total, stitched.PixelHeight);
        var expected = Image(total, bitmap =>
        {
            Page(bitmap, 0, total);
            Edge(bitmap, total);
        });
        AssertSameRows(stitched, expected, new(0, total));
    }

    [Fact]
    public void AShortLastStepIsAddedAtTheEnd()
    {
        // The end of a list often moves less than a step is allowed to add, and nothing comes after it.
        int[] path = [0, 90, 180, 188, 188, 188];
        var stitched = Stitch(path, (bitmap, scroll) => DrawPage(bitmap, scroll, Height));
        int total = Height + path[^1];
        Assert.Equal(total, stitched.PixelHeight);
        var expected = Image(total, bitmap => DrawPage(bitmap, 0, total));
        AssertSameRows(stitched, expected, new(0, total));
    }

    private const int ProcessRow = 28;

    /// <summary>
    /// A dark process list: a few different rows, then many identical ones (Console Window Host, 0%, 0.1 MB) and a
    /// few different rows at the end. The row under <paramref name="pointer"/> is highlighted, as Windows lists do.
    /// </summary>
    private static void DrawProcesses(ScrollTestBitmap bitmap, int scroll, int height, int rows, int? pointer = null)
    {
        bitmap.Fill(0, 0, Width, height, 25 / 255.0);
        for (int row = Math.Max(0, scroll / ProcessRow - 1); row <= Math.Min(rows - 1, (scroll + height) / ProcessRow + 1); row++)
        {
            int y = row * ProcessRow - scroll;
            if (pointer is int hovered && y <= hovered && hovered < y + ProcessRow)
                bitmap.Fill(0, y, Width, ProcessRow, 45 / 255.0);
            bool distinct = row < 6 || row >= rows - 3;
            ulong seed = unchecked((ulong)(distinct ? row + 1 : 0) * 6364136223846793005UL + 1442695040888963407UL);
            bitmap.Fill(12, y + 8, 12, 12, 0.8);
            for (int x = 34 + ScrollTestBitmap.Next(ref seed) % 10; x < 200; x += 10 + ScrollTestBitmap.Next(ref seed) % 24)
                bitmap.Fill(x, y + 9, 5 + ScrollTestBitmap.Next(ref seed) % 14, 10, (150 + ScrollTestBitmap.Next(ref seed) % 100) / 255.0);
            bitmap.Fill(250, y + 9, 10 + ScrollTestBitmap.Next(ref seed) % 30, 10, 0.85);
            bitmap.Fill(310, y + 9, 24, 10, 0.85);
        }
    }

    [Fact]
    public void TheRowUnderThePointerDoesNotDecideTheStepThroughIdenticalRows()
    {
        // Task Manager highlights the row under the pointer, and the highlight stays with the pointer while the rows
        // scroll under it. Through identical rows that highlight lines up best with a step two pixels long, and the
        // end of the list came out with rows lost or repeated. The last step is short and nothing moves after it.
        const int rows = 40, hovered = Height / 2;
        int end = rows * ProcessRow - Height;
        int[] path = [.. Enumerable.Range(0, end / 30 + 1).Select(i => i * 30), end, end, end, end];
        var stitcher = new ScrollStitcher(Image(Height, bitmap => DrawProcesses(bitmap, path[0], Height, rows, hovered)));
        foreach (int position in path.Skip(1))
            stitcher.Add(Image(Height, bitmap => DrawProcesses(bitmap, position, Height, rows, hovered)),
                new Rect(0, hovered - 28, Width, 56), forward: true);
        var stitched = stitcher.Finish();
        Assert.Equal(rows * ProcessRow, stitched.PixelHeight);
        var expected = Image(rows * ProcessRow, bitmap => DrawProcesses(bitmap, 0, rows * ProcessRow, rows));
        AssertSameRows(stitched, expected, new(Height, rows * ProcessRow));
    }

    [Fact]
    public void TheEndOfIdenticalRowsIsNotTakenARowFurther()
    {
        // The list stops after a short step. Later frames are the same as that one, but matched against the last
        // added frame, the identical rows above the end also fit a step a whole row longer, nearer the steps so far.
        const int rows = 40;
        int end = rows * ProcessRow - Height;
        int[] path = [.. Enumerable.Range(0, end / 30 + 1).Select(i => i * 30), end, end, end, end];
        var stitched = Stitch(path, (bitmap, scroll) => DrawProcesses(bitmap, scroll, Height, rows), forward: true);
        Assert.Equal(rows * ProcessRow, stitched.PixelHeight);
        var expected = Image(rows * ProcessRow, bitmap => DrawProcesses(bitmap, 0, rows * ProcessRow, rows));
        AssertSameRows(stitched, expected, new(0, rows * ProcessRow));
    }

    [Fact]
    public void AnAreaSelectedPastTheWindowsBottomAppearsOnceAtTheEnd()
    {
        // An area drawn a little past Task Manager's bottom edge: under the list, padding, the scroll bar, more
        // padding and the border, then the dark desktop below the window. All of it stays put and must not be
        // stitched in under every step.
        const int rows = 40;
        void Below(ScrollTestBitmap bitmap, int bottom)
        {
            bitmap.Fill(0, bottom - 40, Width, 8, 23 / 255.0);
            bitmap.Fill(0, bottom - 32, Width, 2, 137 / 255.0);
            bitmap.Fill(0, bottom - 30, Width, 7, 23 / 255.0);
            bitmap.Fill(0, bottom - 23, Width, 1, 98 / 255.0);
            for (int y = bottom - 22; y < bottom; y++)
                bitmap.Fill(0, y, Width, 1, (6 + (y - bottom + 22) / 7) / 255.0);
        }
        int end = rows * ProcessRow - (Height - 40);
        int[] path = [.. Enumerable.Range(0, end / 30 + 1).Select(i => i * 30), end];
        var stitched = Stitch(path, (bitmap, scroll) =>
        {
            DrawProcesses(bitmap, scroll, Height, rows);
            Below(bitmap, Height);
        }, forward: true);
        int total = Height + path[^1];
        Assert.Equal(total, stitched.PixelHeight);
        var expected = Image(total, bitmap =>
        {
            DrawProcesses(bitmap, 0, total, rows);
            Below(bitmap, total);
        });
        AssertSameRows(stitched, expected, new(0, total));
    }

    [Theory]
    [InlineData(170)]
    [InlineData(150)]
    [InlineData(202)]
    public void RepeatedTextStitchesWithoutSeamsWhileAutoScrolling(int step)
    {
        // Every step fits several shifts a period apart. Whichever is taken, the image must continue the text: no
        // backward guesses that add nothing.
        int[] path = Enumerable.Range(0, 12).Select(i => i * step).ToArray();
        var stitched = Stitch(path, (bitmap, scroll) => DrawRepeatedText(bitmap, scroll, Height), forward: true);
        Assert.True(stitched.PixelHeight > Height, "nothing was added");
        var expected = Image(stitched.PixelHeight, bitmap => DrawRepeatedText(bitmap, 0, stitched.PixelHeight));
        AssertSameRows(stitched, expected, new(0, stitched.PixelHeight));
    }

    [Theory]
    [InlineData(170)]
    [InlineData(200)]
    [InlineData(180)]
    [InlineData(230)]
    public void RepeatedTextIsNotMistakenForAPinnedBanner(int step)
    {
        // Once the steps are known to be large, each one brings in many rows where the same letters sit in the same
        // columns as in the previous frame. Taken for a pinned banner, they hold back most of the frame and every
        // step loses rows.
        int[] path = Enumerable.Range(0, 12).Select(i => i * step).ToArray();
        void Draw(ScrollTestBitmap bitmap, int scroll) => DrawRepeatedText(bitmap, scroll, Height, introLines: 24);
        var stitched = Stitch(path, Draw, forward: true);
        int total = Height + path[^1];
        Assert.Equal(total, stitched.PixelHeight);
        var expected = Image(total, bitmap => DrawRepeatedText(bitmap, 0, total, introLines: 24));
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
