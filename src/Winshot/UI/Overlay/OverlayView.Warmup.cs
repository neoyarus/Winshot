using System.Diagnostics;

namespace Winshot;

public partial class OverlayView
{
    private bool warmingCaptureRendering;

    internal void WarmCaptureRendering()
    {
        var size = new Size(640, 400);
        warmingCaptureRendering = true;
        try
        {
            // Exercise the capture visuals without reading the desktop or saving a remembered tool.
            currentTool = AnnotationTool.Arrow;
            BeautifyEnabled = false;
            Measure(size);
            Arrange(new Rect(size));
            var pixels = new Rect(0, 0, 24, 16);
            ScreenshotImage = CaptureSourceImage = BitmapUtil.Render(pixels.Size, 1,
                context => context.DrawRectangle(Brushes.SlateGray, null, pixels));
            ApplySelection(new Rect(140, 90, 280, 180));
            UpdateLayout();

            var render = new RenderTargetBitmap((int)size.Width, (int)size.Height, 96, 96, PixelFormats.Pbgra32);
            render.Render(this);
        }
        finally
        {
            Reset();
            selectionStart = default;
            moveModeEnabledForCapture = false;
            warmingCaptureRendering = false;
        }
    }

    [SelfTestCheck("overlay.warmup")]
    public static string CheckCaptureWarmup(string outDir)
    {
        var screen = ScreenInfo.FromGlobalPixel(default);
        var controller = OverlayWindowController.PooledController(screen);
        var view = controller.OverlayView;
        var initialTool = view.CurrentTool;

        try
        {
            double cold = Prepare();
            double warm = Prepare();
            return $"Offscreen overlay preparation: {cold:F2} ms cold, {warm:F2} ms warm. Pooled state verified.";
        }
        finally
        {
            OverlayWindowController.RebuildOverlayPool([]);
        }

        double Prepare()
        {
            var start = Stopwatch.GetTimestamp();
            controller.WarmCaptureRendering();
            double elapsed = Stopwatch.GetElapsedTime(start).TotalMilliseconds;
            if (controller.OverlayWindow.IsVisible || controller.OverlayWindow.ShowInTaskbar ||
                controller.HasSelection || controller.SelectionRect != default || view.SelectionRect != default ||
                view.selectionStart != default || view.ShowToolbars || view.CurrentTool != initialTool ||
                view.hasChosenCaptureTool || view.Annotations.Count != 0 || view.ActiveAnnotation != null ||
                view.ScreenshotImage != null || view.CaptureSourceImage != null || view.CachedEffectsScreenshot != null ||
                view.RenderSize != screen.DipSize)
                throw new InvalidOperationException("Warming capture rendering changed the pooled overlay state.");
            if (view.bottomStrip.ButtonViews.Count == 0 || view.rightStrip.ButtonViews.Count == 0 ||
                view.toolOptionsRow.CurrentTool != AnnotationTool.Arrow || view.resolutionBox.PreferredSize.Width <= 0)
                throw new InvalidOperationException("Warming capture rendering did not build the capture chrome.");
            return elapsed;
        }
    }
}
