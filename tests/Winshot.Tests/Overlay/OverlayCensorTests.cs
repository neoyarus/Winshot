using System.Windows.Input;

namespace Winshot.Tests;

/// <summary>A censor shows, and exports, what is under it after it is moved or resized (as in macshot).</summary>
[Collection("Overlay")]
public class OverlayCensorTests
{
    // The test screenshot is red top-left, lime top-right, blue and yellow below, split at (200, 150).
    private static (OverlayView View, Annotation Censor) RedCensor()
    {
        var (view, _) = OverlayTestScope.Create();
        view.ApplySelection(new Rect(0, 0, 400, 300));
        var censor = new Annotation(AnnotationTool.Pixelate, new Point(40, 40), new Point(120, 100), Colors.Black, 0)
        {
            CensorMode = CensorMode.Pixelate,
            SourceImage = view.ScreenshotImage,
            SourceImageBounds = view.CaptureDrawRect,
        };
        censor.BakePixelate();
        view.CommitAnnotation(censor);
        view.SelectAnnotations([censor]);
        Assert.Equal(Colors.Red, Pixel(view, 80, 70));
        return (view, censor);
    }

    private static Color Pixel(OverlayView view, int x, int y) =>
        BitmapUtil.PixelAt(Assert.IsAssignableFrom<BitmapSource>(view.CompositedImage()), x, y);

    [Fact]
    public void AMovedCensorAppliesItsEffectWhereItIsDropped() => OverlayTestScope.Run(() =>
    {
        var (view, censor) = RedCensor();

        view.BeginAnnotationManipulation(new Point(80, 70));
        view.MoveSelectedAnnotations(new Point(280, 70), ModifierKeys.Alt);
        Assert.Null(censor.BakedBlurNSImage); // the translucent preview while dragging
        view.CommitAnnotationManipulationUndo();

        Assert.NotNull(censor.BakedBlurNSImage);
        Assert.Equal(Colors.Lime, Pixel(view, 280, 70));
        Assert.Equal(Colors.Red, Pixel(view, 80, 70));

        view.Undo();
        Assert.Equal(new Point(40, 40), censor.StartPoint);
        Assert.Equal(Colors.Red, Pixel(view, 80, 70));
        Assert.Equal(Colors.Lime, Pixel(view, 280, 70));
    });

    [Fact]
    public void AResizedCensorAppliesItsEffectToItsNewArea() => OverlayTestScope.Run(() =>
    {
        var (view, censor) = RedCensor();

        // The bottom-right handle sits on the selection box, 4 px outside the censor.
        Assert.True(view.HitAnnotationControls(new Point(124, 104), begin: true));
        view.MoveSelectedAnnotations(new Point(304, 104), ModifierKeys.Alt);
        Assert.Null(censor.BakedBlurNSImage); // no stretched copy of the old effect
        view.CommitAnnotationManipulationUndo();

        Assert.Equal(new Rect(40, 40, 260, 60), censor.BoundingRect);
        Assert.NotNull(censor.BakedBlurNSImage);
        Assert.Equal(Colors.Lime, Pixel(view, 280, 70));
        Assert.Equal(Colors.Red, Pixel(view, 60, 70));
    });

    [Fact]
    public void ANudgedCensorAppliesItsEffectAtOnce() => OverlayTestScope.Run(() =>
    {
        var (view, censor) = RedCensor();

        view.NudgeSelectedAnnotations(new Vector(200, 0));

        Assert.NotNull(censor.BakedBlurNSImage);
        Assert.Equal(Colors.Lime, Pixel(view, 280, 70));
    });
}
