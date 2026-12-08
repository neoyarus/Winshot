namespace Winshot.Tests.Intelligence;

public sealed class FaceDetectionTests
{
    private const int Columns = 4, Rows = 4;

    private sealed class Grid
    {
        public float[] Classes { get; } = new float[Columns * Rows];
        public float[] Objectness { get; } = new float[Columns * Rows];
        public float[] Boxes { get; } = new float[Columns * Rows * 4];

        // Writes one raw YuNet prediction: offsets within the grid cell, log-scale size, class and objectness scores.
        public void Set(int stride, int column, int row, float offsetX, float offsetY, double width, double height,
            float classScore, float objectness)
        {
            int index = row * Columns + column;
            Classes[index] = classScore;
            Objectness[index] = objectness;
            Boxes[index * 4] = offsetX;
            Boxes[index * 4 + 1] = offsetY;
            Boxes[index * 4 + 2] = (float)Math.Log(width / stride);
            Boxes[index * 4 + 3] = (float)Math.Log(height / stride);
        }

        public List<(Rect Box, float Score)> Decode(int stride) =>
            FaceDetection.FacesFromOutput(stride, Columns, Rows, Classes, Objectness, Boxes).ToList();
    }

    [Fact]
    public void BoxesAreDecodedFromTheGrid()
    {
        var grid = new Grid();
        // Centre (1.5, 2.5) × 16 = (24, 40); 32×40.
        grid.Set(16, 1, 2, 0.5f, 0.5f, 32, 40, 0.9f, 0.9f);

        var (box, score) = Assert.Single(grid.Decode(16));

        Assert.Equal(new Rect(8, 20, 32, 40), Round(box));
        Assert.Equal(0.9f, score, 3);
    }

    [Fact]
    public void OnlyConfidentFacesAreKept()
    {
        var grid = new Grid();
        grid.Set(8, 0, 0, 0, 0, 20, 24, classScore: 0.9f, objectness: 0.5f);  // √0.45 ≈ 0.67, too unsure
        grid.Set(8, 2, 0, 0, 0, 20, 24, classScore: 1.4f, objectness: -0.2f); // clamped to 0
        grid.Set(8, 3, 3, 0, 0, 20, 24, classScore: 0.8f, objectness: 0.7f);  // √0.56 ≈ 0.75, a small face in a crowd

        var (box, _) = Assert.Single(grid.Decode(8));

        Assert.Equal(new Rect(14, 12, 20, 24), Round(box));
    }

    [Fact]
    public void ATruncatedOutputFindsNoOne()
    {
        var grid = new Grid();
        grid.Set(8, 3, 3, 0, 0, 20, 24, 1, 1);

        Assert.Empty(FaceDetection.FacesFromOutput(8, Columns, Rows + 1, grid.Classes, grid.Objectness, grid.Boxes));
    }

    [Fact]
    public void EachFaceKeepsItsMostConfidentBox()
    {
        var faces = FaceDetection.Suppress([
            (new Rect(100, 100, 40, 50), 0.8f),
            (new Rect(102, 98, 42, 52), 0.93f), // the same face from a neighbouring cell or another size
            (new Rect(106, 124, 24, 22), 0.75f), // its mouth and chin, cut off at a tile's edge
            (new Rect(300, 100, 40, 50), 0.72f), // someone else
        ]);

        Assert.Equal(new[] { new Rect(102, 98, 42, 52), new Rect(300, 100, 40, 50) }, faces);
    }

    [Theory]
    [InlineData(1)]
    [InlineData(FaceDetection.TileSize)]
    [InlineData(FaceDetection.TileSize + 1)]
    [InlineData(2000)]
    [InlineData(14774)]
    public void TilesCoverTheImageAndEveryFaceLiesWholeInOne(int length)
    {
        var starts = FaceDetection.TileStarts(length).ToList();
        var tiles = starts.Select(start => (Start: start, End: Math.Min(length, start + FaceDetection.TileSize))).ToList();

        Assert.Equal(0, starts[0]);
        Assert.Equal(length, tiles[^1].End);
        Assert.All(starts, start => Assert.InRange(start, 0, Math.Max(0, length - FaceDetection.TileSize)));
        int face = Math.Min(length, FaceDetection.TileOverlap);
        for (int top = 0; top + face <= length; top++)
            Assert.Contains(tiles, tile => tile.Start <= top && top + face <= tile.End);
    }

    private static Rect Round(Rect rect) =>
        new(Math.Round(rect.X), Math.Round(rect.Y), Math.Round(rect.Width), Math.Round(rect.Height));
}
