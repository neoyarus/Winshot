namespace Winshot;

public partial class OverlayView
{
    [SelfTestCheck("overlay.render")]
    public static string SelfTestOverlayRender(string outDir)
    {
        var previousStore = Defaults.FilePath;
        var testStore = Path.Combine(Path.GetTempPath(), $"winshot-overlay-render-{Guid.NewGuid():N}.json");
        Defaults.UseStore(testStore);
        try
        {
            var size = new Size(1280, 800);
            var overlay = new OverlayView { Width = size.Width, Height = size.Height };
            var screenshot = BitmapUtil.Render(size, 1, dc =>
            {
                var background = new LinearGradientBrush(Color.FromRgb(25, 49, 77), Color.FromRgb(114, 94, 131), 38);
                dc.DrawRectangle(background, null, new Rect(size));
                dc.DrawRoundedRectangle(Color.FromRgb(240, 244, 250).ToBrush(), null, new Rect(222, 153, 805, 450), 10, 10);
                dc.DrawRoundedRectangle(Color.FromRgb(213, 221, 234).ToBrush(), null, new Rect(222, 153, 805, 40), 10, 10);
                dc.DrawRectangle(Color.FromRgb(221, 229, 240).ToBrush(), null, new Rect(222, 191, 164, 412));
                for (int i = 0; i < 6; i++)
                {
                    dc.DrawRoundedRectangle(Color.FromRgb(186, 198, 218).ToBrush(), null, new Rect(242, 213 + 32 * i, 117, 9), 4, 4);
                    dc.DrawRoundedRectangle(Color.FromRgb(204, 214, 231).ToBrush(), null, new Rect(414, 250 + 46 * i, 500 - i * 19, 12), 6, 6);
                }
                dc.DrawRoundedRectangle(Color.FromRgb(132, 149, 180).ToBrush(), null, new Rect(417, 216, 210, 16), 4, 4);
                dc.DrawEllipse(MacColors.SystemRed.ToBrush(), null, new Point(244, 174), 5, 5);
                dc.DrawEllipse(MacColors.SystemYellow.ToBrush(), null, new Point(261, 174), 5, 5);
                dc.DrawEllipse(MacColors.SystemGreen.ToBrush(), null, new Point(278, 174), 5, 5);
            });
            overlay.Measure(size);
            overlay.Arrange(new Rect(size));
            overlay.ScreenshotImage = screenshot;
            overlay.ApplySelection(new Rect(271, 217, 682, 320));
            overlay.SetAnnotations([
                new Annotation(AnnotationTool.Arrow, new Point(690, 503), new Point(613, 386), MacColors.SystemRed, 4),
                new Annotation(AnnotationTool.Rectangle, new Point(402, 239), new Point(928, 309), MacColors.SystemBlue, 3),
                new Annotation(AnnotationTool.Number, new Point(475, 410), new Point(465, 431), MacColors.SystemOrange, 3) { Number = 1 }
            ]);
            overlay.SelectAnnotations([overlay.Annotations[1]]);
            overlay.UpdateLayout();

            var bitmap = new RenderTargetBitmap((int)size.Width, (int)size.Height, 96, 96, PixelFormats.Pbgra32);
            bitmap.Render(overlay);
            SelfTest.SavePng(bitmap, Path.Combine(outDir, "overlay.png"));
            var inside = new Point(601, 528);
            var outside = new Point(130, 100);
            Color ScreenPixel(Point p) => BitmapUtil.PixelAt(screenshot, (int)p.X, (int)p.Y);
            Color RenderedPixel(Point p) => BitmapUtil.PixelAt(bitmap, (int)p.X, (int)p.Y);
            if (RenderedPixel(inside) != ScreenPixel(inside) || RenderedPixel(outside).B >= ScreenPixel(outside).B)
                throw new InvalidOperationException("The overlay mask did not preserve selection pixels and dim the surrounding screenshot.");
            if (!HasArea(overlay.BottomBarRect) || !HasArea(overlay.RightBarRect))
                throw new InvalidOperationException("The capture toolbars did not receive their layout frames.");
            var crop = overlay.CaptureSelectedRegion();
            if (crop is not { PixelWidth: 682, PixelHeight: 320 })
                throw new InvalidOperationException("The overlay selection did not render at the screenshot's pixel scale.");
            return $"{size.Width:0} × {size.Height:0} overlay, {crop.PixelWidth} × {crop.PixelHeight} selection, {overlay.Annotations.Count} annotations";
        }
        finally
        {
            Defaults.Flush();
            Defaults.UseStore(previousStore);
            File.Delete(testStore);
        }
    }
}
