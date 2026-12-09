namespace Winshot.Tests;

public sealed class TextDetectionTests
{
    private static float[] Map(int stride, int height, params (int Left, int Top, int Width, int Height, float Value)[] blobs)
    {
        var map = new float[stride * height];
        foreach (var (left, top, width, blobHeight, value) in blobs)
            for (int y = top; y < top + blobHeight; y++)
                for (int x = left; x < left + width; x++)
                    map[y * stride + x] = value;
        return map;
    }

    [Fact]
    public void ARegionOfTextBecomesItsBoxGrownByAreaOverPerimeter()
    {
        var map = Map(100, 60, (20, 20, 40, 10, 0.9f));

        var box = Assert.Single(TextDetection.Regions(map, 100, 100, 60));

        // Grown one pixel right and down (41×11), then by 41 × 11 × 1.6 / (2 × 52) on every side.
        double grow = 41.0 * 11 * 1.6 / 104;
        Assert.Equal(20 - grow, box.X, 6);
        Assert.Equal(20 - grow, box.Y, 6);
        Assert.Equal(41 + 2 * grow, box.Width, 6);
        Assert.Equal(11 + 2 * grow, box.Height, 6);
    }

    [Fact]
    public void FaintAndTinyRegionsAreNotText()
    {
        var map = Map(100, 60,
            (5, 5, 30, 8, 0.35f),   // above the pixel threshold, but averaging under 0.5
            (60, 40, 1, 1, 0.99f)); // one pixel: under three pixels on a side even after growing

        Assert.Empty(TextDetection.Regions(map, 100, 100, 60));
    }

    [Fact]
    public void RegionsTouchingAtACornerAreOne()
    {
        var map = Map(100, 60, (10, 10, 10, 10, 0.9f), (21, 21, 10, 10, 0.9f));

        Assert.Single(TextDetection.Regions(map, 100, 100, 60));
    }

    [Fact]
    public void TheMapsPaddingIsIgnoredAndBoxesStayInsideTheImage()
    {
        // 64 values wide, of which 40 are image; text in the padding is not looked at.
        var map = Map(64, 32, (2, 2, 30, 6, 0.9f), (45, 2, 15, 6, 0.9f));

        var box = Assert.Single(TextDetection.Regions(map, 64, 40, 20));

        Assert.True(box.Left >= 0 && box.Top >= 0 && box.Right <= 40 && box.Bottom <= 20, box.ToString());
    }

    [Theory]
    [InlineData(100, 50, false, 128, 64)]
    [InlineData(10, 10, false, 32, 32)]
    [InlineData(1920, 1032, false, 1920, 1056)]
    [InlineData(900, 500, true, 960, 544)]
    [InlineData(961, 500, true, 1920, 1088)]
    public void InputsAreMultiplesOf32OrTheGpusPreparedSizes(int width, int height, bool gpu, int inputWidth, int inputHeight)
    {
        Assert.Equal((inputWidth, inputHeight), TextDetection.InputFor(width, height, gpu));
    }

    [Fact]
    public void ALineCutByATileEdgeIsJoinedButNeighbouringLinesAreNot()
    {
        var joined = TextDetection.JoinCutLines([
            new Rect(0, 100, 220, 20),    // left half of a line
            new Rect(200, 101, 200, 20),  // right half, from the next tile
            new Rect(0, 117, 300, 20),    // the next line, touching it by 3 pixels
        ]);

        Assert.Equal(2, joined.Count);
        Assert.Contains(new Rect(0, 100, 400, 21), joined);
        Assert.Contains(new Rect(0, 117, 300, 20), joined);
    }

    [Fact]
    public void OcrWordsGrowToTheTextAroundThemUpToTheirNeighbours()
    {
        // OCR boxed "Products" from its fourth letter; the detector found the whole line "Products page".
        var line = new OCRTextObservation("Products page", new Rect(40, 12, 60, 10),
        [
            new OCRWord("Products", 0, new Rect(40, 12, 20, 10)),
            new OCRWord("page", 9, new Rect(70, 12, 30, 10)),
        ]);
        var lonely = new OCRTextObservation("elsewhere", new Rect(300, 300, 50, 10),
            [new OCRWord("elsewhere", 0, new Rect(300, 300, 50, 10))]);

        var fitted = TextDetection.FitWords([line, lonely], [new Rect(10, 8, 100, 18)]);

        Assert.Equal(new Rect(10, 8, 60, 18), fitted[0].Words[0].Bounds);   // to the region's start, up to "page"
        Assert.Equal(new Rect(60, 8, 50, 18), fitted[0].Words[1].Bounds);   // from "Products", to the region's end
        Assert.Equal(new Rect(10, 8, 100, 18), fitted[0].BoundingBox);
        Assert.Equal(new Rect(10, 8, 60, 18), fitted[0].BoundingBoxFor(0..8));
        Assert.Equal(lonely.Words[0].Bounds, fitted[1].Words[0].Bounds);     // no text region around it
    }

    [Fact]
    public void AWordKeepsItsHeightWhenTheRegionAroundItIsMuchTaller()
    {
        var line = new OCRTextObservation("Total", new Rect(20, 50, 40, 10), [new OCRWord("Total", 0, new Rect(20, 50, 40, 10))]);

        var fitted = TextDetection.FitWords([line], [new Rect(10, 20, 80, 70)]);

        Assert.Equal(new Rect(10, 50, 80, 10), fitted[0].Words[0].Bounds);
    }
}
