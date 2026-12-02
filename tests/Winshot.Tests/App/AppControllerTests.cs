namespace Winshot.Tests;

public class AppControllerTests
{
    [Fact]
    public void CaptureMenuOrderKeepsKnownUniqueItemsAndAppendsDefaults()
    {
        var order = CaptureMenuItemIDs.ResolveOrder(["scrollCapture", "deleted", "scrollCapture", "captureOCR"]);

        Assert.Equal(new[]
        {
            CaptureMenuItemID.ScrollCapture,
            CaptureMenuItemID.CaptureOCR,
            CaptureMenuItemID.CaptureArea,
            CaptureMenuItemID.CaptureScreen,
            CaptureMenuItemID.QuickCapture,
            CaptureMenuItemID.CaptureLastArea,
        }, order);
    }

    [Theory]
    [InlineData("winshot://capture-fullscreen", "capture-fullscreen", null)]
    [InlineData("winshot://ocr-translate?target=%20zh-CN%20", "ocr-translate", "zh-CN")]
    [InlineData("winshot://ocr-translate?target=%20", "ocr-translate", null)]
    [InlineData("winshot://open?file=C%3A%5CUsers%5CImages%5Ca%2Bb%20%26%20c.png", "open", @"C:\Users\Images\a+b & c.png")]
    [InlineData("winshot://edit?ignored=x&id=first&id=second", "edit", "first")]
    [InlineData("winshot://edit", "edit", null)]
    [InlineData("file:///C:/image.png", null, null)]
    [InlineData("not a URI", null, null)]
    public void ParsesURLCommands(string url, string? command, string? argument) =>
        Assert.Equal((command, argument), AppController.ParseURLSchemeAction(url));

    [Fact]
    public void HandoffResolvesRelativePathsInTheSecondInstance()
    {
        const string relative = @"shots\my capture.png";
        Assert.Equal(Path.GetFullPath(relative), AppController.PrepareForwardedArgument(relative));
        Assert.Equal("winshot://ocr", AppController.PrepareForwardedArgument("winshot://ocr"));
        Assert.Equal("--reopen", AppController.PrepareForwardedArgument("--reopen"));
    }

    [Theory]
    [InlineData(true, true, -1576, -176, -1576, -20)]
    [InlineData(true, false, -324, -176, -324, -20)]
    [InlineData(false, true, -1576, 632, -1576, 440)]
    [InlineData(false, false, -324, 632, -324, 440)]
    public void ThumbnailStackUsesWorkAreaAndScalesSpacing(bool top, bool left, double firstX, double firstY,
        double secondX, double secondY)
    {
        var workArea = new Rect(-1600, -200, 1600, 1000);
        var dipSize = new Size(200, 96);
        var first = AppController.ThumbnailOrigin(workArea, dipSize, top, left, 1.5);
        var second = AppController.ThumbnailOrigin(workArea, new Size(200, 120), top, left, 1.5,
            new Rect(first, new Size(300, 144)));

        Assert.Equal(new Point(firstX, firstY), first);
        Assert.Equal(new Point(secondX, secondY), second);
    }

    [Fact]
    public void StitchPreservesPhysicalPixelsAcrossDifferentDpiDisplays()
    {
        var left = BitmapUtil.FromBgraPixels([0, 0, 255, 255, 0, 0, 255, 255], 2, 1, 96);
        var right = BitmapUtil.FromBgraPixels([255, 0, 0, 255, 255, 0, 0, 255], 2, 1, 144);

        var stitched = AppController.StitchCrossScreenCapture(new Rect(-1, 0, 2, 1), 1.5,
            [(new Rect(-2, 0, 2, 1), left), (new Rect(0, 0, 2, 1), right)]);

        Assert.Equal(2, stitched.PixelWidth);
        Assert.Equal(1, stitched.PixelHeight);
        Assert.Equal(144, stitched.DpiX, 4);
        Assert.Equal(new byte[] { 0, 0, 255, 255, 255, 0, 0, 255 }, BitmapUtil.GetBgraPixels(stitched, out _));
    }

    [Theory]
    [InlineData("v1.2.3", "1.2.3+abcdef", 0)]
    [InlineData("v1.2.3", "1.2.3-beta.10", 1)]
    [InlineData("v1.2.3-beta.10", "v1.2.3-beta.2", 1)]
    [InlineData("v1.2.3-beta.2", "v1.2.3-beta.10", -1)]
    [InlineData("v2.0.0-beta", "1.99.99", 1)]
    public void ComparesReleaseVersions(string left, string right, int order) =>
        Assert.Equal(order, Math.Sign(AppController.CompareReleaseVersions(left, right)));
}
