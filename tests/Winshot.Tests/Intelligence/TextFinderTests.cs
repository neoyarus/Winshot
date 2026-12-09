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

    /// <summary>Reads the given text where a crop covers the given point, and nothing elsewhere; records each crop.</summary>
    private static TextFinder.CropReader Reader(List<(Rect Rect, int Inward)> asked, params (Point At, string Text)[] texts) =>
        (rect, inward) =>
        {
            asked.Add((rect, inward));
            var found = texts.Where(t => rect.Contains(t.At))
                .Select(t => new OCRTextObservation(t.Text, rect, [new OCRWord(t.Text, 0, rect)])).ToArray();
            return Task.FromResult<IReadOnlyList<OCRTextObservation>>(found);
        };

    /// <summary>Ink in the given column ranges (inclusive), at any height.</summary>
    private static Func<Int32Rect, bool[]> Ink(params (int From, int To)[] inked) =>
        band => Enumerable.Range(band.X, band.Width).Select(x => inked.Any(r => x >= r.From && x <= r.To)).ToArray();

    [Fact]
    public async Task LettersJoinedToAWordJoinItsBoxWithoutReading()
    {
        // "48.19k": OCR's box starts at the "8"; the "4" touches it.
        var lines = new[] { Line("8.19k", ("8.19k", new Rect(1166, 482, 54, 14))) };
        var asked = new List<(Rect, int)>();

        var found = await TextFinder.Combine(lines, [new Rect(1150, 476, 80, 26)], Reader(asked), Ink((1158, 1164), (1166, 1219)));

        Assert.Equal(1158, Assert.Single(found.Boxes).Left);
        Assert.Empty(asked);
    }

    [Fact]
    public async Task AWordPastAGapIsReadFromItsOwnCropAndJoinsWhenItReads()
    {
        // "LCP - P50": OCR read "LCP -"; "P50" sits a space further right.
        var lines = new[] { Line("LCP -", ("LCP", new Rect(365, 916, 28, 10)), ("-", new Rect(398, 916, 8, 10))) };
        var asked = new List<(Rect Rect, int Inward)>();

        var found = await TextFinder.Combine(lines, [new Rect(350, 910, 100, 22)],
            Reader(asked, (new Point(425, 921), "P50")), Ink((366, 392), (399, 405), (412, 440)));

        var box = Assert.Single(found.Boxes);
        Assert.Equal(441, box.Right);
        var (rect, inward) = Assert.Single(asked);
        Assert.Equal(393, rect.Left);  // from just after "LCP": the gap is the margin, then "- P50" (a lone dash isn't a word)
        Assert.Equal(-1, inward);      // the crop faces the words on its left: no margin added there
        Assert.Contains(found.Lines, line => line.Text == "P50");
    }

    [Fact]
    public async Task AnIconPastAGapThatDoesNotReadIsLeftOut()
    {
        // An icon, an 8-pixel gap, then "Media".
        var lines = new[] { Line("Media", ("Media", new Rect(75, 74, 43, 12))) };
        var asked = new List<(Rect Rect, int Inward)>();

        var found = await TextFinder.Combine(lines, [new Rect(44, 68, 80, 24)], Reader(asked), Ink((50, 66), (76, 117)));

        var box = Assert.Single(found.Boxes);
        Assert.Equal(75, box.Left);
        Assert.Equal(1, Assert.Single(asked).Inward);
    }

    [Fact]
    public async Task ARegionOcrSkippedIsTextOnlyIfItsCropReads()
    {
        var asked = new List<(Rect Rect, int Inward)>();
        var label = new Rect(1240, 70, 30, 24);   // "EN"
        var icon = new Rect(1456, 9, 21, 21);     // a toolbar icon

        var found = await TextFinder.Combine([], [label, icon], Reader(asked, (new Point(1255, 82), "EN")), Ink());

        Assert.Equal([label], found.Boxes);
        Assert.Equal(2, asked.Count);
        Assert.All(asked, crop => Assert.Equal(0, crop.Inward));
        Assert.Equal("EN", Assert.Single(found.Lines).Text);
    }

    [Fact]
    public async Task OcrWordsTheDetectorMissedAreKept()
    {
        var lines = new[] { Line("Search connection", ("Search", new Rect(1003, 720, 40, 12)), ("connection", new Rect(1046, 720, 47, 12))) };

        var found = await TextFinder.Combine(lines, [new Rect(300, 300, 50, 20)], Reader([]), Ink());

        Assert.Equal(new Rect(1003, 720, 90, 12), Rect.Union(found.Boxes[0], found.Boxes[1]));
    }

    [Fact]
    public async Task BoxesReachAboveAndBelowOcrsShortWordBoxesButStayInTheRegion()
    {
        var lines = new[] { Line("Overview", ("Overview", new Rect(490, 238, 72, 10))) };

        var tall = await TextFinder.Combine(lines, [new Rect(480, 225, 92, 36)], Reader([]), Ink((490, 561)));
        var tight = await TextFinder.Combine(lines, [new Rect(480, 236, 92, 14)], Reader([]), Ink((490, 561)));

        Assert.Equal((232, 254), (Assert.Single(tall.Boxes).Top, Assert.Single(tall.Boxes).Bottom));    // 0.6 × 10 each way
        Assert.Equal((236, 250), (Assert.Single(tight.Boxes).Top, Assert.Single(tight.Boxes).Bottom));  // the region's edges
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

    [Fact]
    public async Task AnIconOcrReadAsALetterIsLeftOutUnlessItsCropReadsAsText()
    {
        // OCR read an eye icon as "O"; the detector boxed it as its own region.
        var lines = new[] { Line("O", ("O", new Rect(715, 323, 16, 12))) };
        var asked = new List<(Rect Rect, int Inward)>();

        var found = await TextFinder.Combine(lines, [new Rect(708, 316, 30, 26)],
            Reader(asked, (new Point(723, 329), "O")), Ink((715, 731)));

        Assert.Empty(found.Boxes);
        Assert.Single(asked);
    }

    [Fact]
    public async Task ACountBesideAnIconIsBoxedWithoutTheIcon()
    {
        // The admin bar's sync icon, a gap, then "4", which OCR read.
        var lines = new[] { Line("4", ("4", new Rect(243, 52, 8, 9))) };
        var asked = new List<(Rect Rect, int Inward)>();

        var found = await TextFinder.Combine(lines, [new Rect(214, 44, 44, 24)], Reader(asked), Ink((219, 236), (243, 250)));

        var box = Assert.Single(found.Boxes);
        Assert.Equal((243, 251), (box.Left, box.Right));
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
