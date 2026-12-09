namespace Winshot.Tests;

public sealed class TextFinderTests
{
    private static OCRTextObservation Line(string text, params (string Word, Rect Box)[] words)
    {
        var placed = new List<OCRWord>();
        int offset = 0;
        foreach (var (word, box) in words)
        {
            int start = text.IndexOf(word, offset, StringComparison.Ordinal);
            placed.Add(new OCRWord(word, start, box));
            offset = start + word.Length;
        }
        var bounds = Rect.Empty;
        foreach (var word in placed) bounds.Union(word.Bounds);
        return new OCRTextObservation(text, bounds, placed);
    }

    /// <summary>Reads the given text where a crop covers the given point (a word boxed like the crop), and nothing
    /// elsewhere; records each crop.</summary>
    private static TextFinder.CropReader Reader(List<(Rect Rect, int Inward)> asked, params (Point At, string Text)[] texts) =>
        (rect, inward) =>
        {
            asked.Add((rect, inward));
            var found = texts.Where(t => rect.Contains(t.At))
                .Select(t => new OCRTextObservation(t.Text, rect, [new OCRWord(t.Text, 0, rect)])).ToArray();
            return Task.FromResult<IReadOnlyList<OCRTextObservation>>(found);
        };

    /// <summary>Ink in the given rectangles (left, top, right, bottom, all inclusive).</summary>
    private static Func<Int32Rect, InkMask> Ink(params (int Left, int Top, int Right, int Bottom)[] blobs) =>
        rect =>
        {
            var mask = new bool[rect.Width * rect.Height];
            for (int y = 0; y < rect.Height; y++)
            for (int x = 0; x < rect.Width; x++)
                mask[y * rect.Width + x] = blobs.Any(b => rect.X + x >= b.Left && rect.X + x <= b.Right && rect.Y + y >= b.Top && rect.Y + y <= b.Bottom);
            return new InkMask(rect, mask);
        };

    [Fact]
    public async Task LettersJoinedToAWordJoinItsBoxWithoutReading()
    {
        // "48.19k": OCR's box starts at the "8"; the "4" touches it.
        var lines = new[] { Line("8.19k", ("8.19k", new Rect(1166, 482, 54, 14))) };
        var asked = new List<(Rect, int)>();

        var found = await TextFinder.Combine(lines, [new Rect(1150, 476, 80, 26)], Reader(asked),
            Ink((1158, 482, 1164, 495), (1166, 482, 1219, 495)));

        var segment = Assert.Single(found);
        Assert.Equal(1158, segment.Box.Left);
        Assert.True(segment.Partial);   // the box reaches a letter past what OCR read
        Assert.Empty(asked);
    }

    [Fact]
    public async Task AWordPastAGapIsReadFromItsOwnCropAndJoinsWhenItReads()
    {
        // "LCP - P50": OCR read "LCP" and a lone dash; "P50" sits a space further right.
        var lines = new[] { Line("LCP -", ("LCP", new Rect(365, 916, 28, 10)), ("-", new Rect(398, 916, 8, 10))) };
        var asked = new List<(Rect Rect, int Inward)>();

        TextFinder.CropReader read = (rect, inward) =>
        {
            asked.Add((rect, inward));
            var p50 = new Rect(412, 916, 29, 10);   // where the crop's reading lies
            return Task.FromResult<IReadOnlyList<OCRTextObservation>>(rect.Contains(new Point(425, 921))
                ? [new OCRTextObservation("P50", p50, [new OCRWord("P50", 0, p50)])] : []);
        };

        var found = await TextFinder.Combine(lines, [new Rect(350, 910, 100, 22)], read,
            Ink((366, 916, 392, 925), (399, 920, 405, 921), (412, 916, 440, 925)));

        var segment = Assert.Single(found);
        Assert.Equal(441, segment.Box.Right);
        Assert.Equal("LCP - P50", segment.Line.Text);   // the dash isn't evidence of text, but it's spelled
        var (rect, inward) = Assert.Single(asked);
        Assert.Equal(393, rect.Left);   // from just after "LCP": the gap is the margin
        Assert.Equal(-1, inward);       // the crop faces the words on its left: no margin added there
    }

    [Fact]
    public async Task ACropReadingOutsideTheCropIsIgnored()
    {
        // The crop of "Zurich" reaches into the line above, which OCR half-reads as "wttzer".
        var asked = new List<(Rect Rect, int Inward)>();
        var region = new Rect(1011, 766, 29, 15);
        TextFinder.CropReader read = (rect, inward) => Task.FromResult<IReadOnlyList<OCRTextObservation>>(
        [
            new OCRTextObservation("wttzer", new Rect(1012, 758, 28, 8), [new OCRWord("wttzer", 0, new Rect(1012, 758, 28, 8))]),
            new OCRTextObservation("Zurich", new Rect(1013, 769, 25, 9), [new OCRWord("Zurich", 0, new Rect(1013, 769, 25, 9))]),
        ]);

        var found = await TextFinder.Combine([], [region], read, Ink((1013, 769, 1037, 777)));

        Assert.Equal("Zurich", Assert.Single(found).Line.Text);
    }

    [Fact]
    public async Task AnIconPastAGapThatDoesNotReadIsLeftOut()
    {
        var lines = new[] { Line("Media", ("Media", new Rect(75, 74, 43, 12))) };
        var asked = new List<(Rect Rect, int Inward)>();

        var found = await TextFinder.Combine(lines, [new Rect(44, 68, 80, 24)], Reader(asked),
            Ink((50, 70, 66, 90), (76, 74, 117, 86)));

        var segment = Assert.Single(found);
        Assert.Equal(75, segment.Box.Left);
        Assert.Equal(1, Assert.Single(asked).Inward);
        Assert.Equal("Media", segment.Line.Text);
    }

    [Fact]
    public async Task BoxesFitTheLettersInkAboveAndBelowOcrsShortBoxes()
    {
        // OCR boxed "Overview" from x-height to baseline; its capitals reach 4 pixels higher and a descender 3 lower.
        // The next line starts 4 blank rows further down.
        var lines = new[] { Line("Overview", ("Overview", new Rect(490, 238, 72, 10))) };

        var found = await TextFinder.Combine(lines, [new Rect(480, 225, 92, 50)], Reader([]),
            Ink((490, 234, 561, 250), (490, 255, 561, 270)));

        var box = Assert.Single(found).Box;
        Assert.Equal((234, 251), (box.Top, box.Bottom));
    }

    [Fact]
    public async Task ARegionOcrSkippedIsTextOnlyIfItsCropReads()
    {
        var asked = new List<(Rect Rect, int Inward)>();
        var label = new Rect(1240, 70, 30, 24);   // "EN"
        var icon = new Rect(1456, 9, 21, 21);     // a toolbar icon

        var found = await TextFinder.Combine([], [label, icon], Reader(asked, (new Point(1255, 82), "EN")),
            Ink((1245, 76, 1265, 88), (1460, 12, 1474, 27)));

        var segment = Assert.Single(found);
        Assert.Equal("EN", segment.Line.Text);
        Assert.Equal(2, asked.Count);
        Assert.All(asked, crop => Assert.Equal(0, crop.Inward));
    }

    [Fact]
    public async Task OcrWordsTheDetectorMissedAreKept()
    {
        var lines = new[] { Line("Search connection", ("Search", new Rect(1003, 720, 40, 12)), ("connection", new Rect(1046, 720, 47, 12))) };

        var found = await TextFinder.Combine(lines, [new Rect(300, 300, 50, 20)], Reader([]), Ink());

        var segment = Assert.Single(found);
        Assert.Equal(new Rect(1003, 720, 90, 12), segment.Box);
        Assert.Equal("Search connection", segment.Line.Text);
    }

    [Theory]
    [InlineData("Media", true)]
    [InlineData("EN", true)]
    [InlineData("4", true)]
    [InlineData("10%", true)]
    [InlineData("O", false)]   // a circle icon
    [InlineData("D", false)]   // a folder icon
    [InlineData("@", false)]
    [InlineData("•", false)]
    public void LoneLettersAndSymbolsAreNotEvidenceOfText(string read, bool text)
    {
        Assert.Equal(text, TextFinder.IsText(read));
    }

    [Theory]
    [InlineData("00", false)]    // a grid icon beside "Dashboard"
    [InlineData("OO", false)]
    [InlineData("100", true)]
    [InlineData("80", true)]
    [InlineData("0ms", true)]
    [InlineData("P50", true)]
    public void ACropReadingOfOnlyRoundShapesIsAnIcon(string read, bool text)
    {
        Assert.Equal(text, TextFinder.IsReadText(read));
    }

    [Fact]
    public async Task AnIconOcrReadAsALetterIsLeftOutUnlessItsCropReadsAsText()
    {
        var lines = new[] { Line("O", ("O", new Rect(715, 323, 16, 12))) };
        var asked = new List<(Rect Rect, int Inward)>();

        var found = await TextFinder.Combine(lines, [new Rect(708, 316, 30, 26)], Reader(asked, (new Point(723, 329), "O")),
            Ink((715, 323, 731, 335)));

        Assert.Empty(found);
        Assert.Single(asked);
    }

    [Fact]
    public async Task ACountBesideAnIconIsBoxedWithoutTheIcon()
    {
        var lines = new[] { Line("4", ("4", new Rect(243, 52, 8, 9))) };

        var found = await TextFinder.Combine(lines, [new Rect(214, 44, 44, 24)], Reader([]),
            Ink((219, 48, 236, 64), (243, 52, 250, 60)));

        var box = Assert.Single(found).Box;
        Assert.Equal((243, 251), (box.Left, box.Right));
    }

    [Fact]
    public async Task APartialSegmentIsReadAgainAndKeepsTheFullerReading()
    {
        var partial = new TextFinder.Segment(new Rect(812, 234, 130, 18),
            Line("-time HTTP", ("-time", new Rect(850, 236, 45, 14)), ("HTTP", new Rect(898, 236, 40, 14))), true);
        var whole = new TextFinder.Segment(new Rect(100, 100, 50, 18), Line("Pages", ("Pages", new Rect(100, 102, 50, 14))), false);
        var asked = new List<(Rect Rect, int Inward)>();

        var completed = await TextFinder.Complete([partial, whole], Reader(asked, (new Point(870, 243), "Real-time HTTP")));

        Assert.Equal(["Real-time HTTP", "Pages"], completed.Select(segment => segment.Line.Text));
        Assert.Equal(2, Assert.Single(asked).Inward);   // only the partial one, with a small margin all round
    }

    [Fact]
    public void SegmentsReadInRowsFromLeftToRight()
    {
        TextFinder.Segment At(string text, double x, double y) =>
            new(new Rect(x, y, 60, 16), new OCRTextObservation(text, new Rect(x, y, 60, 16)), false);

        var ordered = TextFinder.InReadingOrder([At("Security Events", 1168, 236), At("Overview", 490, 238),
            At("Visits", 379, 322), At("Real-time HTTP", 815, 235), At("10%", 628, 321)]);

        Assert.Equal(["Overview", "Real-time HTTP", "Security Events", "Visits", "10%"], ordered.Select(segment => segment.Line.Text));
    }

    [Theory]
    [InlineData(new[] { 0, 0, 1, 1, 0, 1, 1, 1 }, 7, -1, 2, 2, -1, -1)]          // a one-column gap joins
    [InlineData(new[] { 1, 1, 0, 0, 0, 1, 1, 1 }, 7, -1, 3, 5, 1, 0)]            // a three-column gap stops the walk
    [InlineData(new[] { 1, 1, 1, 0, 0, 0, 1, 0, 1, 1 }, 0, 1, 3, 2, 6, 9)]       // to the right, with more beyond
    public void JoinedWalksInkUntilAGap(int[] ink, int from, int step, int gap, int reached, int near, int far)
    {
        Assert.Equal((reached, near, far), TextFinder.Joined(ink.Select(v => v == 1).ToArray(), from, step, gap));
    }
}
