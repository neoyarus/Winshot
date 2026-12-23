using System.Windows.Interop;

namespace Winshot.Tests.Overlay;

[Collection("Overlay")]
public sealed class OverlayVideoMemoryTests
{
    [Fact]
    public void AHiddenOverlayRendersInSoftwareUntilItIsShownAgain()
    {
        KeyboardShortcutMatcherTests.RunSta(() =>
        {
            var controller = new OverlayWindowController(ScreenInfo.Primary);
            try
            {
                var target = HwndSource.FromHwnd(controller.WindowNumber)!.CompositionTarget;
                Assert.Equal(RenderMode.Default, target.RenderMode);

                controller.OverlayWindow.RenderOnGpu(false);
                Assert.Equal(RenderMode.SoftwareOnly, target.RenderMode);

                controller.OverlayWindow.RenderOnGpu(true);
                Assert.Equal(RenderMode.Default, target.RenderMode);
            }
            finally { controller.TearDown(); }
        });
    }

    [Fact]
    public void AClosedOverlayIgnoresTheRenderMode()
    {
        KeyboardShortcutMatcherTests.RunSta(() =>
        {
            var controller = new OverlayWindowController(ScreenInfo.Primary);
            controller.TearDown();
            controller.OverlayWindow.RenderOnGpu(false);
            controller.OverlayWindow.RenderOnGpu(true);
        });
    }
}

[Collection("Overlay")]
public sealed class VideoMemoryFlushTests
{
    [Fact]
    public async Task AFlushStopsWhileACaptureIsUnderWay()
    {
        var busy = VideoMemoryTrim.Busy;
        try
        {
            VideoMemoryTrim.Busy = () => true;
            Assert.False(await VideoMemoryTrim.FlushAsync([]));
            VideoMemoryTrim.Busy = () => false;
            Assert.True(await VideoMemoryTrim.FlushAsync([]));
        }
        finally { VideoMemoryTrim.Busy = busy; }
    }
}

public sealed class ModelIdleTests
{
    [Fact]
    public async Task ModelsUsedJustNowStayLoaded()
    {
        InferenceDevices.ModelsUsed();
        Assert.False(InferenceDevices.ModelsIdle);
        Assert.True(InferenceDevices.IdleRelease >= TimeSpan.FromSeconds(30));
        Assert.False(await InferenceDevices.ReleaseModelsAsync(ifIdle: true));
    }
}
