using ZXing;
using ZXing.QrCode;

namespace Winshot;

internal static class IntelligenceSelfTests
{
    private const string FixtureUrl = "https://example.com/winshot";

    [SelfTestCheck("intelligence.ocr")]
    public static string Ocr(string outDir)
    {
        var qr = CreateQrCode();
        VisionOCR.EnsureMicroQrNativeLibrary();
        using var micro = new ZXingCpp.Barcode("12345", ZXingCpp.BarcodeFormat.MicroQRCode);
        using var options = new ZXingCpp.WriterOptions { Scale = 5, AddQuietZones = true };
        using var pixels = micro.ToImage(options);
        var microQr = BitmapSource.Create(pixels.Width, pixels.Height, 96, 96, PixelFormats.Gray8, null, pixels.ToArray(), pixels.Width);
        var input = BitmapUtil.Render(new Size(640, 260), 1, dc =>
        {
            dc.DrawRectangle(Brushes.White, null, new Rect(0, 0, 640, 260));
            dc.DrawText(UIFonts.Text("Winshot text recognition", 32, Colors.Black), new Point(24, 36));
            dc.DrawImage(qr, new Rect(486, 106, 128, 128));
            dc.DrawImage(microQr, new Rect(340, 124, pixels.Width, pixels.Height));
        });
        SelfTest.SavePng(input, Path.Combine(outDir, "ocr-input.png"));
        var result = VisionOCR.PerformTextAndQRCodeRecognitionAsync(input).GetAwaiter().GetResult();
        if (!result.Text.Contains("Winshot text recognition", StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Windows OCR did not recognize the fixture text.");
        if (!result.QrCodes.Any(code => code.Value == FixtureUrl && code.Bounds is { Width: > 0, Height: > 0 }))
            throw new InvalidOperationException("The QR payload or geometry was missing.");
        if (!result.QrCodes.Any(code => code.Value == "12345" && code.Bounds is { Width: > 0, Height: > 0 }))
            throw new InvalidOperationException("The Micro QR payload or geometry was missing.");

        int width = (int)Windows.Media.Ocr.OcrEngine.MaxImageDimension + 96;
        var wide = BitmapUtil.Render(new Size(width, 150), 1, dc =>
        {
            dc.DrawRectangle(Brushes.White, null, new Rect(0, 0, width, 150));
            dc.DrawText(UIFonts.Text("Large image geometry", 30, Colors.Black), new Point(width - 400, 42));
        });
        var lines = VisionOCR.PerformTextRecognitionAsync(wide).GetAwaiter().GetResult();
        if (!lines.Any(line => line.Text.Contains("Large image geometry", StringComparison.OrdinalIgnoreCase) &&
            Math.Abs(line.BoundingBox.Left - (width - 400)) < 12 && line.BoundingBox.Top is > 42 and < 65))
            throw new InvalidOperationException("Downscaled OCR did not map boxes to the source pixels.");
        return $"{result.Text.Split('\n').Length} OCR line(s), {result.QrCodes.Count} QR code(s), large-image geometry verified";
    }

    [SelfTestCheck("intelligence.ocrwindow")]
    public static string OcrWindow(string outDir)
    {
        var qr = CreateQrCode();
        var controller = new OCRResultController("", qr, [new QRCodePayload(FixtureUrl)]);
        var view = controller.Content;
        var size = new Size(720, 460);
        view.Measure(size);
        view.Arrange(new Rect(size));
        view.UpdateLayout();
        var bitmap = new RenderTargetBitmap(1440, 920, 192, 192, PixelFormats.Pbgra32);
        bitmap.Render(view);
        SelfTest.SavePng(bitmap, Path.Combine(outDir, "ocr-window.png"));
        controller.Close();
        return "OCR and QR window content rendered at 2×";
    }

    [SelfTestCheck("intelligence.bgremove")]
    public static string BackgroundRemoval(string outDir)
    {
        if (!BackgroundRemover.IsAvailable) return "Skipped (ISNet model absent)";
        var image = BitmapUtil.Render(new Size(320, 240), 1, dc =>
        {
            dc.DrawRectangle(Brushes.LightSkyBlue, null, new Rect(0, 0, 320, 240));
            dc.DrawEllipse(Brushes.DarkSlateBlue, null, new Point(160, 215), 73, 9);
            dc.DrawRoundedRectangle(Brushes.Red, null, new Rect(108, 94, 104, 119), 32, 32);
            dc.DrawEllipse(Brushes.SandyBrown, null, new Point(160, 75), 41, 40);
            dc.DrawEllipse(Brushes.Black, null, new Point(146, 69), 4, 4);
            dc.DrawEllipse(Brushes.Black, null, new Point(174, 69), 4, 4);
            dc.DrawEllipse(Brushes.Firebrick, null, new Point(160, 88), 11, 4);
        });
        SelfTest.SavePng(image, Path.Combine(outDir, "bgremove-input.png"));
        var output = BackgroundRemover.RemoveBackgroundAsync(image).GetAwaiter().GetResult() ??
            throw new InvalidOperationException("ISNet produced no foreground image.");
        var pixels = BitmapUtil.GetBgraPixels(output, out _);
        bool transparent = false, opaque = false;
        for (int i = 3; i < pixels.Length; i += 4)
        {
            transparent |= pixels[i] == 0;
            opaque |= pixels[i] > 240;
        }
        if (!transparent || !opaque) throw new InvalidOperationException("The foreground matte did not contain both opacity levels.");
        SelfTest.SavePng(output, Path.Combine(outDir, "bgremove-output.png"));
        return $"{image.PixelWidth}×{image.PixelHeight} → {output.PixelWidth}×{output.PixelHeight}, with a transparent background";
    }

    private static BitmapSource CreateQrCode()
    {
        var writer = new BarcodeWriterPixelData
        {
            Format = BarcodeFormat.QR_CODE,
            Options = new QrCodeEncodingOptions { Width = 432, Height = 432, Margin = 2 },
        };
        var code = writer.Write(FixtureUrl);
        return BitmapUtil.FromBgraPixels(code.Pixels, code.Width, code.Height);
    }
}
