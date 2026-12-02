namespace Winshot.Tests;

public sealed class AnnotationGeometryTests
{
    [Fact]
    public void HitTestingFollowsTheDrawnControlPointAndAnchorSpline()
    {
        var bent = Make(AnnotationTool.Line, new(0, 0), new(100, 0));
        bent.ControlPoint = new Point(50, 100);
        Assert.Equal(new Rect(0, 0, 100, 100), bent.BoundingRect);
        Assert.True(bent.HitTest(new Point(50, 74)));
        Assert.False(bent.HitTest(new Point(50, 50)));

        var arrow = Make(AnnotationTool.Arrow, new(0, 0), new(100, 100));
        arrow.AnchorPoints = [new(0, 0), new(100, 0), new(100, 100)];
        Assert.True(arrow.HasMultiAnchor);
        Assert.True(arrow.HitTest(new Point(50, 1)));
        Assert.True(arrow.HitTest(new Point(99, 50)));
        Assert.False(arrow.HitTest(new Point(40, 60)));
    }

    [Fact]
    public void ShapesUseClockwiseCanvasRotationAndSeeThroughHollowCenters()
    {
        var rectangle = Make(AnnotationTool.Rectangle, new(130, 80), new(50, 60));
        Assert.Equal(new Rect(50, 60, 80, 20), rectangle.BoundingRect);
        Assert.True(rectangle.HitTest(new Point(50, 70), 2));
        Assert.False(rectangle.HitTest(new Point(90, 70), 2));
        rectangle.Rotation = Math.PI / 2;
        Assert.True(rectangle.HitTest(new Point(90, 30), 2));
        Assert.False(rectangle.HitTest(new Point(50, 70), 2));
        rectangle.RectFillStyle = RectFillStyle.Fill;
        Assert.True(rectangle.HitTest(new Point(90, 70), 2));

        var ellipse = Make(AnnotationTool.Ellipse, new(0, 0), new(200, 100));
        Assert.True(ellipse.HitTest(new Point(100, 100)));
        Assert.False(ellipse.HitTest(new Point(2, 98)));
        Assert.False(ellipse.HitTest(new Point(100, 50)));
    }

    [Fact]
    public void NumberPointerExtendsBoundsAndRemainsSelectable()
    {
        var number = Make(AnnotationTool.Number, new(30, 30), new(150, 80));
        Assert.Equal(10, number.BoundingRect.Left);
        Assert.True(number.BoundingRect.Right > 150);
        Assert.True(number.HitTest(new Point(115, 65), 2));
        Assert.False(number.HitTest(new Point(140, 25), 2));
    }

    [Fact]
    public void LoupeLensMovesSeparatelyFromItsRoot()
    {
        var lens = Make(AnnotationTool.Loupe, new(0, 20), new(80, 80));
        lens.LoupeSourceRect = new Rect(120, 100, 30, 30);
        Assert.Equal(new Rect(10, 20, 60, 60), lens.LoupeLensSquareRect);
        lens.Move(15, 20);
        Assert.Equal(new Point(15, 40), lens.StartPoint);
        Assert.Equal(new Rect(120, 100, 30, 30), lens.LoupeSourceRect);
        lens.LoupeMagnification = 3;
        lens.SyncLoupeSourceToMagnification();
        Assert.Equal(new Rect(125, 105, 20, 20), lens.LoupeSourceRect);
        Assert.True(lens.HitTest(new Point(135, 115)));
    }

    [Fact]
    public void MovingAndRestoringACensorKeepsItsBakedPixels()
    {
        var censor = Make(AnnotationTool.Pixelate, new(10, 10), new(50, 50));
        var baked = BitmapUtil.Empty(15, 15);
        censor.BakedBlurNSImage = baked;
        var snapshot = censor.Clone();
        censor.Move(50, 70);
        Assert.Same(baked, censor.BakedBlurNSImage);
        censor.BakedBlurNSImage = null;
        censor.CopyProperties(snapshot);
        Assert.Equal(new Point(10, 10), censor.StartPoint);
        Assert.Same(baked, censor.BakedBlurNSImage);
    }

    [Fact]
    public void SquareAngleAndRaySnapsUseCanvasCoordinates()
    {
        var origin = new Point(50, 50);
        var clipped = new Point(150, 150).ClampedAlongRay(origin, new Rect(10, 10, 90, 80));
        Assert.Equal(new Point(90, 90), clipped);
        Assert.Equal(new Point(41, 41), AnnotationToolHandlerExtensions.SnapSquare(new Point(45, 41), origin));

        var snapped = AnnotationToolHandlerExtensions.Snap45(new Point(100, 20), origin);
        Assert.Equal(snapped.X - origin.X, origin.Y - snapped.Y, 9);
        Assert.Equal((new Point(100, 20) - origin).Length, (snapped - origin).Length, 9);
    }

    [Fact]
    public void PencilSmoothingKeepsEndpointsAndInterpolatesPressure()
    {
        var points = new[] { new Point(0, 0), new Point(1, 10), new Point(3, 4) };
        var smoothed = PencilToolHandler.ChaikinSmooth(points, 2);
        Assert.Equal(points[0], smoothed[0]);
        Assert.Equal(points[^1], smoothed[^1]);
        Assert.Equal(12, smoothed.Count);
        Assert.Equal<double>([0, .25, .5, .75, 1], PencilToolHandler.InterpolateToCount([0, 1], 5));
    }

    private static Annotation Make(AnnotationTool tool, Point from, Point to) => new(tool, from, to, Colors.Crimson, 4);
}
