namespace Winshot.Tests.Overlay;

[Collection("Overlay")]
public sealed class OverlayActivityIndicatorTests
{
    [Fact]
    public void TheIndicatorShowsUntilEveryRunningJobEnds()
    {
        KeyboardShortcutMatcherTests.RunSta(() =>
        {
            var controller = new OverlayWindowController(ScreenInfo.Primary);
            var view = controller.OverlayView;
            try
            {
                var faces = view.BeginWork();
                var background = view.BeginWork();
                Assert.True(view.IsWorking);

                view.EndWork(faces);
                Assert.True(view.IsWorking);
                view.EndWork(background);
                Assert.False(view.IsWorking);
            }
            finally { controller.TearDown(); }
        });
    }

    [Fact]
    public void JobsFromAnEarlierCaptureDontEndANewOnesIndicator()
    {
        KeyboardShortcutMatcherTests.RunSta(() =>
        {
            var controller = new OverlayWindowController(ScreenInfo.Primary);
            var view = controller.OverlayView;
            try
            {
                var earlier = view.BeginWork();
                view.Reset();
                Assert.False(view.IsWorking);

                var current = view.BeginWork();
                view.EndWork(earlier);
                Assert.True(view.IsWorking);
                view.EndWork(current);
                Assert.False(view.IsWorking);
            }
            finally { controller.TearDown(); }
        });
    }
}
