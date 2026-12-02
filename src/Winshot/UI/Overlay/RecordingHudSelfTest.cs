namespace Winshot;

internal static class RecordingHudSelfTest
{
    [SelfTestCheck("recording.hud")]
    public static string Render(string outDir)
    {
        Save(RecordingHUDPanel.Snapshot(), 164, 32, "recording-hud");
        Save(RecordingHUDPanel.Snapshot(paused: true), 164, 32, "recording-hud-paused");
        Save(SelectionBorderOverlay.Snapshot(new Rect(16, 16, 288, 148)), 320, 180, "recording-selection");
        Save(MouseHighlightOverlay.Snapshot(), 128, 128, "recording-ripple");
        Save(KeystrokeOverlay.Snapshot(), 360, 160, "recording-keystroke");
        var chart = new byte[160 * 100 * 4];
        for (int y = 0; y < 100; y++)
            for (int x = 0; x < 160; x++)
            {
                int pixel = (y * 160 + x) * 4;
                chart[pixel] = (byte)(80 + x);
                chart[pixel + 1] = (byte)(50 + y);
                chart[pixel + 2] = (byte)(90 + (x + y) / 3);
            }
        var image = BitmapSource.Create(160, 100, 96, 96, PixelFormats.Bgr32, null, chart, 160 * 4);
        image.Freeze();
        Save(WebcamOverlay.Snapshot(image, WebcamShape.Circle), 120, 120, "recording-webcam");
        Save(WebcamOverlay.Snapshot(image, WebcamShape.RoundedRect), 120, 120, "recording-webcam-rounded");
        return "7 overlay PNGs at 2×";

        void Save(FrameworkElement element, int width, int height, string name)
        {
            element.Measure(new Size(width, height));
            element.Arrange(new Rect(0, 0, width, height));
            element.UpdateLayout();
            var target = new RenderTargetBitmap(width * 2, height * 2, 192, 192, PixelFormats.Pbgra32);
            target.Render(element);
            SelfTest.SavePng(target, Path.Combine(outDir, name + ".png"));
        }
    }
}
