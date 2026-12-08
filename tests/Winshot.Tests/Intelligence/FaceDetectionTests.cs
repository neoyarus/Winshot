namespace Winshot.Tests.Intelligence;

public sealed class FaceDetectionTests
{
    // A 32×16 input: stride 8 has 4×2 cells, stride 16 has 2×1 and stride 32 one, each with two anchor sizes.
    private const int Width = 32, Height = 16, Priors = (4 * 2 + 2 * 1 + 1) * 2;

    private sealed class Output
    {
        public float[] Boxes { get; } = new float[Priors * 4];
        public float[] Scores { get; } = new float[Priors * 2];

        // Writes one raw RetinaFace prediction: centre offsets and log sizes in variance units, then the face score.
        public void Set(int prior, float offsetX, float offsetY, double widthRatio, double heightRatio, float score)
        {
            Boxes[prior * 4] = offsetX / 0.1f;
            Boxes[prior * 4 + 1] = offsetY / 0.1f;
            Boxes[prior * 4 + 2] = (float)(Math.Log(widthRatio) / 0.2);
            Boxes[prior * 4 + 3] = (float)(Math.Log(heightRatio) / 0.2);
            Scores[prior * 2] = 1 - score;
            Scores[prior * 2 + 1] = score;
        }

        public List<(Rect Box, float Score)> Decode(int width = Width, int height = Height) =>
            FaceDetection.FacesFromOutput(width, height, Boxes, Scores);
    }

    [Fact]
    public void BoxesAreDecodedFromTheirAnchors()
    {
        var output = new Output();
        // Stride 8, row 1, column 2, the 32-pixel anchor: centre (20, 12), moved by half an anchor right and up.
        output.Set((1 * 4 + 2) * 2 + 1, 0.5f, -0.5f, 1.5, 1, 0.95f);

        var (box, score) = Assert.Single(output.Decode());

        Assert.Equal(new Rect(12, -20, 48, 32), Round(box));
        Assert.Equal(0.95f, score, 3);
    }

    [Fact]
    public void TheLargestAnchorsComeLast()
    {
        var output = new Output();
        output.Set(Priors - 1, 0, 0, 1, 1, 0.99f); // stride 32, 512-pixel anchor, centred at (16, 16)

        var (box, _) = Assert.Single(output.Decode());

        Assert.Equal(new Rect(-240, -240, 512, 512), Round(box));
    }

    [Fact]
    public void OnlyConfidentFacesAreKept()
    {
        var output = new Output();
        output.Set(0, 0, 0, 1, 1, 0.84f); // a hand
        output.Set(4, 0, 0, 1, 1, 0.86f);

        var (box, _) = Assert.Single(output.Decode());

        Assert.Equal(new Rect(12, -4, 16, 16), Round(box));
    }

    [Fact]
    public void AnOutputForAnotherSizeFindsNoOne()
    {
        var output = new Output();
        output.Set(0, 0, 0, 1, 1, 1);

        Assert.Empty(output.Decode(Width + 8, Height));
    }

    [Fact]
    public void EachFaceKeepsItsMostConfidentBox()
    {
        var faces = FaceDetection.Suppress([
            (new Rect(100, 100, 40, 50), 0.9f),
            (new Rect(102, 98, 42, 52), 0.99f), // the same face from a neighbouring prior or another size
            (new Rect(106, 124, 24, 22), 0.88f), // its mouth and chin, cut off at a tile's edge
            (new Rect(300, 100, 40, 50), 0.86f), // someone else
        ]);

        Assert.Equal(new[] { new Rect(102, 98, 42, 52), new Rect(300, 100, 40, 50) }, faces);
    }

    [Theory]
    [InlineData(1)]
    [InlineData(FaceDetection.MaxTile)]
    [InlineData(FaceDetection.MaxTile + 1)]
    [InlineData(2160)]
    [InlineData(3840)]
    [InlineData(14774)]
    public void TilesCoverTheImageAndOverlapByTheLargestFaceLeftToFind(int length)
    {
        var spans = FaceDetection.TileSpans(length);

        Assert.Equal(0, spans[0].Start);
        Assert.Equal(length, spans[^1].Start + spans[^1].Length);
        Assert.All(spans, span => Assert.InRange(span.Length, 1, FaceDetection.MaxTile));
        for (int k = 1; k < spans.Count; k++)
            Assert.True(spans[k - 1].Start + spans[k - 1].Length - spans[k].Start >= FaceDetection.TileOverlap);
    }

    private static Rect Round(Rect rect) =>
        new(Math.Round(rect.X), Math.Round(rect.Y), Math.Round(rect.Width), Math.Round(rect.Height));
}
