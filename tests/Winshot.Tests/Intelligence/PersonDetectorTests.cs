namespace Winshot.Tests.Intelligence;

public sealed class PersonDetectorTests
{
    private const int Rows = 80 * 80 + 40 * 40 + 20 * 20;

    private static float[] EmptyOutput() => new float[Rows * PersonDetector.OutputColumns];

    // Writes one raw YOLOX prediction: offsets within the grid cell, log-scale size, objectness, class scores.
    private static void Set(float[] output, int stride, int gridX, int gridY, float offsetX, float offsetY,
        double width, double height, float objectness, float person, float otherClass = 0)
    {
        int row = stride switch
        {
            8 => gridY * 80 + gridX,
            16 => 6400 + gridY * 40 + gridX,
            _ => 8000 + gridY * 20 + gridX,
        };
        int offset = row * PersonDetector.OutputColumns;
        output[offset] = offsetX;
        output[offset + 1] = offsetY;
        output[offset + 2] = (float)Math.Log(width / stride);
        output[offset + 3] = (float)Math.Log(height / stride);
        output[offset + 4] = objectness;
        output[offset + 5] = person;
        output[offset + 6] = otherClass;
    }

    [Fact]
    public void BoxesAreDecodedFromTheGridAndScaledBackToTheSource()
    {
        var output = EmptyOutput();
        // Centre (10.5, 20.5) × 8 = (84, 164) at the 640 input; 32×48 there.
        Set(output, 8, 10, 20, 0.5f, 0.5f, 32, 48, 0.9f, 0.9f);

        var people = PersonDetector.PeopleFromOutput(output, scale: 0.5, imageWidth: 1280, imageHeight: 720);

        var box = Assert.Single(people);
        Assert.Equal(new Rect(136, 280, 64, 96), Round(box));
    }

    [Fact]
    public void OnlyConfidentPeopleAreKept()
    {
        var output = EmptyOutput();
        Set(output, 16, 5, 5, 0, 0, 64, 128, objectness: 0.9f, person: 0.1f, otherClass: 0.95f); // a confident non-person
        Set(output, 16, 25, 5, 0, 0, 64, 128, objectness: 0.3f, person: 0.5f);                  // 0.15, too unsure
        Set(output, 32, 15, 10, 0, 0, 96, 192, objectness: 0.6f, person: 0.5f);                 // 0.3, a small person in a photo

        var people = PersonDetector.PeopleFromOutput(output, 1, 640, 640);

        var box = Assert.Single(people);
        Assert.Equal(new Rect(432, 224, 96, 192), Round(box));
    }

    [Fact]
    public void OverlappingPredictionsOfOnePersonBecomeOneBox()
    {
        var output = EmptyOutput();
        Set(output, 8, 40, 40, 0.5f, 0.5f, 100, 200, 0.9f, 0.95f);
        Set(output, 8, 41, 40, -0.5f, 0.5f, 104, 196, 0.9f, 0.8f); // same centre, weaker
        Set(output, 8, 10, 10, 0.5f, 0.5f, 60, 120, 0.9f, 0.9f);   // someone else

        var people = PersonDetector.PeopleFromOutput(output, 1, 640, 640);

        Assert.Equal(2, people.Count);
        Assert.Equal(new Rect(274, 224, 100, 200), Round(people[0]));
    }

    [Fact]
    public void BoxesStayInsideTheImage()
    {
        var output = EmptyOutput();
        Set(output, 32, 0, 0, 0, 0, 200, 300, 0.9f, 0.9f);

        var box = Assert.Single(PersonDetector.PeopleFromOutput(output, 2, 300, 200));

        Assert.Equal(new Rect(0, 0, 50, 75), Round(box));
    }

    [Fact]
    public void ATruncatedOutputFindsNoOne()
    {
        var output = new float[100 * PersonDetector.OutputColumns];
        output[4] = output[5] = 1;

        Assert.Empty(PersonDetector.PeopleFromOutput(output, 1, 640, 640));
    }

    private static Rect Round(Rect rect) =>
        new(Math.Round(rect.X), Math.Round(rect.Y), Math.Round(rect.Width), Math.Round(rect.Height));

    [Fact]
    public void AFaceOutsideEveryPersonAddsItsHeadAndShoulders()
    {
        // An avatar YOLOX missed: its face, 30×32 at (878, 228).
        var people = PersonDetector.WithFaces([], [new Rect(878, 228, 30, 32)], 1920, 1080);

        Assert.Equal(new Rect(848, 212, 90, 112), Assert.Single(people));
    }

    [Fact]
    public void AFaceInsideAPersonAddsNothing()
    {
        var person = new Rect(1245, 268, 170, 474);

        var people = PersonDetector.WithFaces([person], [new Rect(1299, 279, 42, 52)], 1920, 1080);

        Assert.Equal([person], people);
    }

    [Fact]
    public void AHeadAndShouldersBoxStaysInsideTheImage()
    {
        var people = PersonDetector.WithFaces([], [new Rect(4, 2, 20, 20)], 200, 50);

        Assert.Equal(new Rect(0, 0, 44, 50), Assert.Single(people));
    }
}
