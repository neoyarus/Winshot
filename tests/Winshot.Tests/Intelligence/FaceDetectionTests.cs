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

        public List<(Rect Box, float Score)> Decode(int width = Width, int height = Height, float threshold = 0.85f) =>
            FaceDetection.FacesFromOutput(width, height, Boxes, Scores, threshold);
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
    public void SmallFacesNeedMoreConfidence()
    {
        var faces = FaceDetection.Faces([
            (new Rect(10, 10, 12, 16), 0.88f),  // an ear in a crowd
            (new Rect(100, 10, 10, 14), 0.99f), // a face in a chat avatar
            (new Rect(200, 10, 40, 50), 0.86f),
        ]);

        Assert.Equal(new[] { new Rect(100, 10, 10, 14), new Rect(200, 10, 40, 50) }, faces);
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
        var spans = FaceDetection.TileSpans(length, FaceDetection.MaxTile, FaceDetection.TileOverlap);

        Assert.Equal(0, spans[0].Start);
        Assert.Equal(length, spans[^1].Start + spans[^1].Length);
        Assert.All(spans, span => Assert.InRange(span.Length, 1, FaceDetection.MaxTile));
        for (int k = 1; k < spans.Count; k++)
            Assert.True(spans[k - 1].Start + spans[k - 1].Length - spans[k].Start >= FaceDetection.TileOverlap);
    }

    // A 2×2 BGRA image: blue 0/100 on the top row, 200/40 on the bottom; green and red stay at their means.
    private static FaceDetection.Region TwoByTwo(int left = 0, int top = 0) => FaceDetection.Region.FromBgra(
        [0, 117, 123, 255, 100, 117, 123, 255, 200, 117, 123, 255, 40, 117, 123, 255], left, top, 2, 2, 2, 2);

    [Fact]
    public void AViewAtItsOwnSizeCopiesThePixelsMinusTheMeans()
    {
        var planes = new float[3 * 4];

        TwoByTwo().Sample(0, 0, 1, 2, 2, planes);

        Assert.Equal(new float[] { -104, -4, 96, -64, 0, 0, 0, 0, 0, 0, 0, 0 }, planes);
    }

    [Fact]
    public void AnEnlargedViewInterpolatesAndShowsTheMeanOutsideTheImage()
    {
        var planes = new float[3 * 16];

        TwoByTwo().Sample(0, 0, 2, 4, 4, planes);

        // Output (1, 1) shows image point (0.25, 0.25); output (0, 0) shows (-0.25, -0.25), a quarter outside.
        Assert.Equal(0.75 * 0.75 * -104 + 0.75 * 0.25 * -4 + 0.25 * 0.75 * 96 + 0.25 * 0.25 * -64, planes[5], 3);
        Assert.Equal(0.75 * 0.75 * -104, planes[0], 3);
        Assert.Equal(0, planes[16 + 5], 3);
    }

    [Fact]
    public void AViewCanFillTheCornerOfPaddedPlanesWithRawValues()
    {
        var planes = new float[3 * 3 * 3];

        TwoByTwo().Sample(0, 0, 1, 2, 2, planes, 3, 3, subtractMean: false);

        Assert.Equal(new float[] { 0, 100, 0, 200, 40, 0, 0, 0, 0 }, planes[..9]);
        Assert.Equal(117, planes[9]);
    }

    [Fact]
    public void YuNetProposalsAreDecodedFromItsGrid()
    {
        float[] classes = new float[16], objectness = new float[16], boxes = new float[64];
        // Stride 16, 4×4 cells: row 2, column 1 holds a 32×40 face centred at (24, 40).
        int index = 2 * 4 + 1;
        (classes[index], objectness[index]) = (0.9f, 0.9f);
        (boxes[index * 4], boxes[index * 4 + 1]) = (0.5f, 0.5f);
        (boxes[index * 4 + 2], boxes[index * 4 + 3]) = ((float)Math.Log(32 / 16.0), (float)Math.Log(40 / 16.0));
        (classes[0], objectness[0]) = (0.1f, 0.3f); // √0.03 ≈ 0.17, under the floor

        var (box, score) = Assert.Single(FaceDetection.YuNetFaces(16, 4, 4, classes, objectness, boxes, 0.2f));

        Assert.Equal(new Rect(8, 20, 32, 40), Round(box));
        Assert.Equal(0.9f, score, 3);
    }

    [Fact]
    public void ScreenshotPixelsAreReadAsTheyAreWhateverTheirFourthByte()
    {
        var image = BitmapSource.Create(1, 1, 96, 96, PixelFormats.Bgr32, null, new byte[] { 10, 20, 30, 0 }, 4);
        var planes = new float[3];

        FaceDetection.Region.Read(image, new Int32Rect(0, 0, 1, 1)).Sample(0, 0, 1, 1, 1, planes);

        Assert.Equal(new float[] { 10 - 104, 20 - 117, 30 - 123 }, planes);
    }

    [Fact]
    public void PremultipliedPixelsShowTheWhiteCanvasThroughTheirTransparency()
    {
        // Half-transparent black: premultiplied (0, 0, 0, 128) over white is 127.
        var image = BitmapSource.Create(1, 1, 96, 96, PixelFormats.Pbgra32, null, new byte[] { 0, 0, 0, 128 }, 4);
        var planes = new float[3];

        FaceDetection.Region.Read(image, new Int32Rect(0, 0, 1, 1)).Sample(0, 0, 1, 1, 1, planes);

        Assert.Equal(new float[] { 127 - 104, 127 - 117, 127 - 123 }, planes);
    }

    [Fact]
    public void TransparentPixelsShowTheWhiteCanvas()
    {
        var region = FaceDetection.Region.FromBgra([0, 0, 0, 0], 0, 0, 1, 1, 1, 1);
        var planes = new float[3];

        region.Sample(0, 0, 1, 1, 1, planes);

        Assert.Equal(new float[] { 255 - 104, 255 - 117, 255 - 123 }, planes);
    }

    private static Rect Round(Rect rect) =>
        new(Math.Round(rect.X), Math.Round(rect.Y), Math.Round(rect.Width), Math.Round(rect.Height));
}
