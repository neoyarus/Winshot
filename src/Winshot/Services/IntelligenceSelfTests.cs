using System.Diagnostics;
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
        if (output.PixelWidth != image.PixelWidth || output.PixelHeight != image.PixelHeight)
            throw new InvalidOperationException("Background removal changed the image size.");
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

    [SelfTestCheck("intelligence.people")]
    public static string PersonDetection(string outDir)
    {
        if (!PersonDetector.IsAvailable) return "Skipped (YOLOX model absent)";
        var image = BitmapUtil.Render(new Size(960, 540), 1, dc =>
        {
            dc.DrawRectangle(Brushes.WhiteSmoke, null, new Rect(0, 0, 960, 540));
            dc.DrawRectangle(Brushes.SteelBlue, null, new Rect(0, 0, 960, 56));
            for (int row = 0; row < 8; row++)
                dc.DrawRoundedRectangle(row % 2 == 0 ? Brushes.LightGray : Brushes.Gainsboro, null,
                    new Rect(40, 90 + row * 52, 600, 36), 6, 6);
            dc.DrawRoundedRectangle(Brushes.DodgerBlue, null, new Rect(700, 90, 200, 44), 10, 10);
        });
        SelfTest.SavePng(image, Path.Combine(outDir, "people-input.png"));
        var watch = Stopwatch.StartNew();
        var people = PersonDetector.DetectPeopleAsync(image).GetAwaiter().GetResult();
        if (people.Count != 0) throw new InvalidOperationException($"YOLOX found {people.Count} people in a window with none.");
        return $"No people in a plain window ({watch.ElapsedMilliseconds} ms including model load)";
    }

    [SelfTestCheck("intelligence.faces")]
    public static string FaceDetectionCheck(string outDir)
    {
        if (!FaceDetection.IsAvailable) return "Skipped (RetinaFace model absent)";
        var image = BitmapUtil.Render(new Size(960, 540), 1, dc =>
        {
            dc.DrawRectangle(Brushes.WhiteSmoke, null, new Rect(0, 0, 960, 540));
            dc.DrawRectangle(Brushes.SteelBlue, null, new Rect(0, 0, 960, 56));
            for (int row = 0; row < 8; row++)
                dc.DrawText(UIFonts.Text($"Message {row + 1} from the team", 18, Colors.Black), new Point(40, 90 + row * 52));
            dc.DrawEllipse(Brushes.LightSlateGray, null, new Point(760, 200), 60, 60);
        });
        SelfTest.SavePng(image, Path.Combine(outDir, "faces-input.png"));
        var watch = Stopwatch.StartNew();
        var faces = FaceDetection.DetectFacesAsync(image).GetAwaiter().GetResult();
        if (faces.Count != 0) throw new InvalidOperationException($"RetinaFace found {faces.Count} faces in a window with none.");
        return $"No faces in a plain window ({watch.ElapsedMilliseconds} ms including model load)";
    }

    [SelfTestCheck("intelligence.text")]
    public static string TextDetectionCheck(string outDir)
    {
        if (!TextDetection.IsAvailable) return "Skipped (PP-OCRv5 text detector absent)";
        // Text Windows OCR tends to miss: a short label, a lone digit, and light text on a coloured button.
        var items = new (string Text, Point At, Color Foreground, double Size)[]
        {
            ("Winshot finds this sentence", new Point(24, 28), Colors.Black, 20),
            ("EN", new Point(24, 92), Colors.DimGray, 13),
            ("3", new Point(120, 92), Colors.Black, 13),
            ("GET STARTED", new Point(340, 96), Colors.White, 14),
        };
        var image = BitmapUtil.Render(new Size(640, 200), 1, dc =>
        {
            dc.DrawRectangle(Brushes.White, null, new Rect(0, 0, 640, 200));
            dc.DrawRoundedRectangle(Brushes.DodgerBlue, null, new Rect(320, 84, 150, 40), 6, 6);
            foreach (var (text, at, foreground, size) in items) dc.DrawText(UIFonts.Text(text, size, foreground), at);
        });
        SelfTest.SavePng(image, Path.Combine(outDir, "text-input.png"));
        var watch = Stopwatch.StartNew();
        var boxes = TextDetection.DetectTextAsync(image).GetAwaiter().GetResult() ??
            throw new InvalidOperationException("The text detector produced no result.");
        long elapsed = watch.ElapsedMilliseconds;
        foreach (var (text, at, foreground, size) in items)
        {
            var label = UIFonts.Text(text, size, foreground);
            var center = new Point(at.X + label.Width / 2, at.Y + label.Height / 2);
            if (!boxes.Any(box => box.Contains(center)))
                throw new InvalidOperationException($"No text box covers \"{text}\".");
        }
        var blank = BitmapUtil.Render(new Size(320, 200), 1, dc =>
            dc.DrawRectangle(new LinearGradientBrush(Colors.WhiteSmoke, Colors.SteelBlue, 90), null, new Rect(0, 0, 320, 200)));
        var none = TextDetection.DetectTextAsync(blank).GetAwaiter().GetResult();
        if (none is not { Count: 0 }) throw new InvalidOperationException($"Found {none?.Count} text boxes in a blank gradient.");

        // All Text keeps only what Windows OCR confirms: labels yes, icons (alone or beside a label) no.
        var ring = new Pen(Brushes.DimGray, 3);
        var labels = new (string Text, Point At)[] { ("Settings", new Point(76, 38)), ("Order 4815 shipped", new Point(76, 108)) };
        var icons = new Point[] { new(42, 50), new(360, 50) };
        var ui = BitmapUtil.Render(new Size(480, 160), 1, dc =>
        {
            dc.DrawRectangle(Brushes.White, null, new Rect(0, 0, 480, 160));
            foreach (var center in icons)
            {
                dc.DrawEllipse(null, ring, center, 10, 10);
                dc.DrawEllipse(Brushes.DimGray, null, center, 3, 3);
            }
            foreach (var (text, at) in labels) dc.DrawText(UIFonts.Text(text, 18, Colors.Black), at);
        });
        SelfTest.SavePng(ui, Path.Combine(outDir, "text-icons-input.png"));
        var found = TextFinder.FindAsync(ui).GetAwaiter().GetResult().Boxes;
        foreach (var (text, at) in labels)
        {
            var label = UIFonts.Text(text, 18, Colors.Black);
            if (!found.Any(box => box.Contains(new Point(at.X + label.Width / 2, at.Y + label.Height / 2))))
                throw new InvalidOperationException($"All Text did not cover \"{text}\".");
        }
        if (icons.FirstOrDefault(icon => found.Any(box => box.Contains(icon))) is { X: > 0 } covered)
            throw new InvalidOperationException($"All Text covered the icon at {covered}.");
        return $"{boxes.Count} text box(es) covering all {items.Length} labels ({elapsed} ms including model load); none in a blank image; " +
               $"All Text covered {labels.Length} labels and no icons";
    }

    /// <summary>Times each feature's models on the CPU and on each GPU, as Winshot does once to choose where each
    /// runs. <c>Winshot.exe --selftest &lt;dir&gt; intelligence.devices</c> shows the numbers on any PC.</summary>
    [SelfTestCheck("intelligence.devices")]
    public static string Devices(string outDir)
    {
        if (!FaceDetection.IsAvailable) return "Skipped (RetinaFace model absent)";
        var devices = InferenceDevices.Gpus().Prepend(InferenceDevices.Cpu).ToList();
        var lines = new List<string>();
        foreach (var work in Enum.GetValues<InferenceWork>())
        {
            var times = new List<(InferenceDevice Device, double Milliseconds)>();
            var parts = new List<string>();
            foreach (var device in devices)
            {
                try
                {
                    if (InferenceDevices.Benchmark(work, device) is not double milliseconds) continue;
                    times.Add((device, milliseconds));
                    parts.Add($"{device.Name} {milliseconds:0} ms");
                }
                catch (Exception error) { parts.Add($"{device.Name} failed ({error.GetType().Name}: {error.Message})"); }
            }
            if (parts.Count == 0) continue;
            string chosen = times.Count > 0 ? InferenceDevices.Fastest(times).Name : "none";
            lines.Add($"{InferenceDevices.Label(work)}: {string.Join(", ", parts)} -> {chosen}");
        }
        File.WriteAllLines(Path.Combine(outDir, "devices.txt"), lines);
        return string.Join("; ", lines);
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
