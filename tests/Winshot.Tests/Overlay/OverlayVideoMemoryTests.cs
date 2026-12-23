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

public sealed class GpuModelIdleTests
{
    [Fact]
    public async Task ModelsInUseAreNotIdleAndNothingUnloadsWhenNoneIsOnTheGpu()
    {
        InferenceDevices.ModelsUsed();
        Assert.False(InferenceDevices.ModelsIdle);
        Assert.True(InferenceDevices.GpuIdleRelease >= TimeSpan.FromSeconds(30));
        // No model has been loaded on a GPU in the tests, so there is nothing to unload.
        Assert.False(await InferenceDevices.ReleaseGpuModelsAsync());
    }
}
