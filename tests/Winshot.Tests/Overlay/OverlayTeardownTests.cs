namespace Winshot.Tests.Overlay;

[Collection("Overlay")]
public sealed class OverlayTeardownTests
{
    [Fact]
    public void AnOverlayWhoseWindowAlreadyClosedTearsDownQuietly()
    {
        KeyboardShortcutMatcherTests.RunSta(() =>
        {
            var controller = new OverlayWindowController(ScreenInfo.Primary);
            // WPF closes every window when Winshot quits, before the pooled overlays are torn down.
            controller.OverlayWindow.Close();

            controller.TearDown();
            controller.Dismiss();

            Assert.Equal(IntPtr.Zero, controller.WindowNumber);
        });
    }
}
