using SkiaSharp;

namespace Winshot;

public static class ServicesSelfTest
{
    [SelfTestCheck("services.beautify")]
    public static string Beautify(string outDir)
    {
        string directory = AppPaths.Ensure(Path.Combine(outDir, "beautify"));
        var original = SampleImage();
        var modes = new[] { ("window", BeautifyMode.Window, false), ("rounded", BeautifyMode.Rounded, false),
            ("snapped", BeautifyMode.Window, true) };

        foreach (var (name, mode, snapped) in modes)
        {
            for (int i = 0; i < BeautifyRenderer.Styles.Count; i++)
            {
                var config = new BeautifyConfig(mode, i, IsWindowSnap: snapped);
                var output = BeautifyRenderer.Render(original, config);
                AssertBeautifySize(original, output, config);
                if (BitmapUtil.PixelAt(output, 0, 0).A != 255) throw new InvalidOperationException($"Gradient {i} has an unpainted edge.");
                SelfTest.SavePng(output, Path.Combine(directory, $"{name}-{i:00}.png"));
            }

            var clear = new BeautifyConfig(mode, IsWindowSnap: snapped, BackgroundEnabled: false);
            var transparent = BeautifyRenderer.Render(original, clear);
            if (BitmapUtil.PixelAt(transparent, 0, 0).A != 0) throw new InvalidOperationException("The disabled background is opaque.");
            SelfTest.SavePng(transparent, Path.Combine(directory, $"{name}-transparent.png"));

            var custom = clear with { BackgroundEnabled = true, CustomBackgroundImage = original, BackgroundBlur = 12 };
            custom.PrepareBackgroundCache();
            SelfTest.SavePng(BeautifyRenderer.Render(original, custom), Path.Combine(directory, $"{name}-custom.png"));
        }

        return $"{BeautifyRenderer.Styles.Count} gradients ({BeautifyRenderer.Styles.Count(style => style.MeshDef is not null)} mesh) × {modes.Length} modes, plus transparent and custom backgrounds";
    }

    [SelfTestCheck("services.encode")]
    public static string Encode(string outDir)
    {
        string directory = AppPaths.Ensure(Path.Combine(outDir, "encode"));
        var sample = SampleImage();
        var results = new List<string>();
        foreach (var format in Enum.GetValues<ImageEncoder.Format>())
        {
            if (!ImageEncoder.IsFormatAvailable(format)) { results.Add($"{format.DisplayName}: unavailable"); continue; }
            var prepared = new ImageEncoder.PreparedImage(sample, format, downscaleRetina: true);
            byte[] bytes = prepared.Encode() ?? throw new InvalidOperationException($"{format.DisplayName} encoding failed.");
            int width, height;
            if (format == ImageEncoder.Format.Webp)
            {
                using var webp = SKBitmap.Decode(bytes) ?? throw new InvalidOperationException("WebP decoding failed.");
                (width, height) = (webp.Width, webp.Height);
            }
            else
            {
                var decoded = BitmapUtil.LoadFromBytes(bytes);
                (width, height) = (decoded.PixelWidth, decoded.PixelHeight);
            }
            if (width != 240 || height != 144) throw new InvalidOperationException($"{format.DisplayName} has invalid dimensions.");
            File.WriteAllBytes(Path.Combine(directory, $"sample.{format.FileExtension}"), bytes);
            results.Add($"{format.DisplayName}: {width}×{height}, {bytes.Length:N0} bytes");
        }
        return string.Join(" | ", results);
    }

    private static void AssertBeautifySize(BitmapSource original, BitmapSource output, BeautifyConfig config)
    {
        Size size = BitmapUtil.PointSize(original);
        Rect content = BeautifyRenderer.ContentRect(size, config);
        double scale = BitmapUtil.ScaleOf(original);
        if (output.PixelWidth != (int)Math.Round((content.Right + config.Padding) * scale) ||
            output.PixelHeight != (int)Math.Round((content.Bottom + config.Padding) * scale))
            throw new InvalidOperationException("Beautify changed the expected pixel dimensions.");
    }

    private static BitmapSource SampleImage() => BitmapUtil.Render(new Size(240, 144), 2, dc =>
    {
        dc.DrawRoundedRectangle(Color.FromRgb(247, 249, 253).ToBrush(), null, new Rect(0, 0, 240, 144), 10, 10);
        dc.DrawRectangle(Color.FromRgb(232, 236, 245).ToBrush(), null, new Rect(14, 16, 212, 13));
        dc.DrawRectangle(Color.FromRgb(42, 54, 84).ToBrush(), null, new Rect(14, 41, 77, 85));
        dc.DrawRectangle(Color.FromRgb(208, 219, 246).ToBrush(), null, new Rect(103, 41, 123, 39));
        dc.DrawRectangle(Color.FromRgb(193, 226, 219).ToBrush(), null, new Rect(103, 87, 123, 39));
    });
}
