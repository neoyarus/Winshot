namespace Winshot.Tests;

public sealed class ScrollCaptureHUDPlacementTests
{
    private static readonly Rect NotchedScreen = new(0, 0, 1728, 1117);
    private static readonly Rect NotchedVisible = new(0, 37, 1728, 1004);
    private static readonly Rect PlainScreen = new(1728, 0, 2560, 1440);
    private static readonly Rect PlainVisible = new(1728, 25, 2560, 1415);
    private static readonly Size HudSize = new(260, 44);
    private const double NotchInset = 37;

    private static Rect Frame(Rect selection, bool notched = true)
    {
        var screen = notched ? NotchedScreen : PlainScreen;
        Rect yDown = new(selection.X, screen.Height - selection.Bottom, selection.Width, selection.Height);
        return ScrollCaptureHUDPanel.HudFrame(HudSize, yDown, screen, notched ? NotchedVisible : PlainVisible,
            notched ? NotchInset : 0);
    }

    [Fact]
    public void TheHUDSitsBelowTheSelectionWhenThereIsRoom()
    {
        var selection = new Rect(400, 400, 600, 300);
        var hud = Frame(selection);
        Assert.True(hud.Top > NotchedScreen.Height - selection.Top);
        Assert.InRange(hud.Left + hud.Width / 2, 699, 701);
    }

    [Fact]
    public void TheHUDMovesAboveWhenThereIsNoRoomBelow()
    {
        var selection = new Rect(400, 90, 600, 500);
        var hud = Frame(selection);
        Assert.True(hud.Bottom < NotchedScreen.Height - selection.Bottom);
    }

    [Fact]
    public void AFullHeightSelectionKeepsTheHUDClearOfTheNotch()
    {
        var hud = Frame(new Rect(300, 0, 900, 1117));
        Assert.True(hud.Top >= NotchInset);
        Assert.True(hud.Bottom <= NotchedVisible.Bottom);
    }

    [Fact]
    public void AFullScreenSelectionStillLeavesAClickableHUD()
    {
        var hud = Frame(NotchedScreen);
        Assert.True(hud.Top >= NotchInset);
        Assert.True(NotchedScreen.Contains(hud));
    }

    [Fact]
    public void TheHUDIsNeverPlacedInTheNotchBandForAnySelection()
    {
        for (double y = 0; y <= 1000; y += 125)
            for (double height = 50; height <= 1100; height += 175)
            {
                var hud = Frame(new Rect(200, y, 800, height));
                Assert.True(hud.Top >= NotchInset, $"Selection at y={y}, h={height} placed the HUD at {hud}.");
            }
    }

    [Fact]
    public void OnAPlainDisplayTheHUDStaysUnderTheMenuBar() =>
        Assert.True(Frame(new Rect(2000, 0, 800, 1440), notched: false).Top >= PlainVisible.Top);

    [Fact]
    public void TheHUDStaysOnASecondDisplay()
    {
        var hud = Frame(new Rect(1800, 200, 600, 400), notched: false);
        Assert.True(hud.Left >= PlainVisible.Left);
        Assert.True(hud.Right <= PlainVisible.Right);
    }

    [Fact]
    public void ASelectionAtTheLeftEdgeKeepsTheHUDOnScreen() =>
        Assert.True(Frame(new Rect(0, 300, 120, 200)).Left >= NotchedVisible.Left);

    [Fact]
    public void ASelectionAtTheRightEdgeKeepsTheHUDOnScreen() =>
        Assert.True(Frame(new Rect(1600, 300, 128, 200)).Right <= NotchedVisible.Right);

    [Fact]
    public void TheHUDKeepsItsSize() => Assert.Equal(HudSize, Frame(new Rect(100, 100, 400, 300)).Size);

    [Fact]
    public void ADegenerateSelectionDoesNotProduceAnOffscreenHUD()
    {
        foreach (var selection in new[] { new Rect(0, 0, 0, 0), new Rect(-500, -500, 10, 10), new Rect(5000, 5000, 10, 10) })
        {
            var hud = Frame(selection);
            Assert.True(hud.Left >= NotchedVisible.Left, $"Selection {selection}");
            Assert.True(hud.Right <= NotchedVisible.Right, $"Selection {selection}");
            Assert.True(hud.Top >= NotchInset, $"Selection {selection}");
            Assert.True(hud.Bottom <= NotchedVisible.Bottom, $"Selection {selection}");
        }
    }

    [Fact]
    public void PreviewPrefersTheRightAndFlipsWhenOnlyTheLeftFits()
    {
        var monitor = new Rect(0, 0, 1200, 800);
        Assert.Equal(ScrollCapturePreviewPanel.Side.Right, ScrollCapturePreviewPanel.PreviewSide(new Rect(300, 0, 500, 600), monitor));
        Assert.Equal(ScrollCapturePreviewPanel.Side.Left, ScrollCapturePreviewPanel.PreviewSide(new Rect(350, 0, 700, 600), monitor));
        Assert.Null(ScrollCapturePreviewPanel.PreviewSide(new Rect(100, 0, 1000, 600), monitor));
    }

    [Fact]
    public void PreviewGrowsUpFromTheSelectionAndStopsAtTheWorkArea()
    {
        var selection = new Rect(300, 80, 500, 600);
        var workArea = new Rect(0, 30, 1200, 770);
        var growing = ScrollCapturePreviewPanel.PreviewFrame(selection, workArea, ScrollCapturePreviewPanel.Side.Right, new Size(500, 750));
        Assert.Equal(new Rect(812, 385.25, 200, 296), growing);
        var clamped = ScrollCapturePreviewPanel.PreviewFrame(selection, workArea, ScrollCapturePreviewPanel.Side.Right, new Size(500, 9000));
        Assert.Equal(50, clamped.Top);
        Assert.Equal(681.25, clamped.Bottom);
    }
}
