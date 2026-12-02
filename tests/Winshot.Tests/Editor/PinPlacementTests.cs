using System.Windows;
using Xunit;

namespace Winshot.Tests;

public class PinPlacementTests
{
    private static readonly Rect Main = new(0, 0, 1440, 900);
    private static readonly Rect Work = new(0, 25, 1440, 805);
    private static readonly Rect External = new(-1920, -480, 1920, 1080);

    private static Rect Frame(Size size, Rect? source = null, Point? contentOrigin = null,
        PinPlacement placement = PinPlacement.CaptureLocation, Rect[]? screens = null) =>
        PinWindowController.InitialFrame(size, source is { } rect ? new PinSource(rect, contentOrigin) : null,
            placement, screens ?? [Main, External], Work);

    [Fact]
    public void CenterModeIgnoresSourceAndCapsLargeImages()
    {
        var size = new Size(2880, 1800);
        var result = Frame(size, new Rect(10, 10, 300, 200), placement: PinPlacement.ScreenCenter);
        Assert.Equal(Work.Height * .8, result.Height, 6);
        Assert.Equal(Work.Height * .8 * 1.6, result.Width, 6);
        Assert.Equal(Work.X + Work.Width / 2, result.X + result.Width / 2);
        Assert.Equal(Work.Y + Work.Height / 2, result.Y + result.Height / 2);
    }

    [Fact]
    public void CaptureUsesItsOriginalDisplayAndClampsWindowPadding()
    {
        var source = new Rect(-1800, -420, 400, 150);
        Assert.Equal(source, Frame(source.Size, source));
        var pin = Frame(new Size(550, 340), source);
        Assert.Equal(External.Top, pin.Top);
        Assert.True(External.Contains(pin));
    }

    [Fact]
    public void CapturedContentRemainsInPlaceAcrossDisplays()
    {
        var source = new Rect(-200, 140, 600, 300);
        Assert.Equal(source, Frame(source.Size, source));
        Assert.Equal(new Rect(-248, 64, 696, 424),
            Frame(new Size(696, 424), source, new Point(48, 76)));
    }

    [Fact]
    public void SubpixelOverlapDoesNotMakeAPinSpanDisplays()
    {
        var source = new Rect(440.5, 50, 1000, 100);
        var right = new Rect(1440, 0, 1920, 1080);
        var frame = Frame(new Size(1096, 196), source, new Point(48, 48), screens: [Main, right]);
        Assert.True(Main.Contains(frame));
    }

    [Fact]
    public void MissingDisplayFallsBackToCenter()
    {
        var size = new Size(300, 200);
        Assert.Equal(Frame(size), Frame(size, new Rect(5000, 5000, 300, 200)));
    }

    [Fact]
    public void FullDisplayCaptureUsesTheEightyPercentCap()
    {
        var frame = Frame(Main.Size, Main);
        Assert.Equal(1152, frame.Width);
        Assert.Equal(720, frame.Height);
        Assert.True(Main.Contains(frame));
    }
}
