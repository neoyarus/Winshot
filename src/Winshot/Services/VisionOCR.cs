using System.Runtime.InteropServices;
using System.Runtime.InteropServices.WindowsRuntime;
using Windows.Globalization;
using Windows.Graphics.Imaging;
using Windows.Media.Ocr;
using Windows.System.UserProfile;
using ZXing;

namespace Winshot;

public static partial class VisionOCR
{
    private static readonly Lazy<bool> MicroQrNativeLibrary = new(() =>
    {
        NativeLibrary.SetDllImportResolver(typeof(ZXingCpp.BarcodeReader).Assembly, (name, _, _) =>
            string.Equals(Path.GetFileNameWithoutExtension(name), "ZXing", StringComparison.OrdinalIgnoreCase)
                ? NativeLibrary.Load(Path.Combine(AppPaths.InstallDirectory, "Winshot.ZXing.Native.dll"))
                : IntPtr.Zero);
        return true;
    });

    public static IReadOnlyList<string> UserLanguages()
    {
        var languages = GlobalizationPreferences.Languages.ToList();
        if (Defaults.String("appLanguage") is { Length: > 0 } app && app != "system")
            languages.Add(app);
        return languages;
    }

    public static IReadOnlyList<string> RecognitionLanguages(IReadOnlyList<string> preferred, IReadOnlyList<string> supported) =>
        SelectRecognitionLanguages(preferred, supported, includeEnglishOnly: false);

    private static IReadOnlyList<string> SelectRecognitionLanguages(IReadOnlyList<string> preferred,
        IReadOnlyList<string> supported, bool includeEnglishOnly)
    {
        var candidates = supported.Select(tag => (Tag: tag, Key: LanguageKey(tag))).ToList();
        var result = new List<string>();
        foreach (var tag in preferred)
        {
            var wanted = LanguageKey(tag);
            var sameScript = candidates.Where(pair => pair.Key.Language == wanted.Language && pair.Key.Script == wanted.Script);
            var match = sameScript.FirstOrDefault(pair => pair.Key.Region == wanted.Region).Tag ?? sameScript.FirstOrDefault().Tag;
            if (match != null && !result.Contains(match)) result.Add(match);
        }
        var english = candidates.FirstOrDefault(pair => pair.Key is { Language: "en", Region: "us" }).Tag ??
            candidates.FirstOrDefault(pair => pair.Key.Language == "en").Tag;
        if (english != null && !result.Any(tag => LanguageKey(tag).Language == "en")) result.Add(english);
        return !includeEnglishOnly && result.All(tag => LanguageKey(tag).Language == "en") ? [] : result;
    }

    private static (string Language, string Script, string Region) LanguageKey(string tag)
    {
        var parts = tag.ToLowerInvariant().Split('-', '_');
        var region = parts.Skip(1).FirstOrDefault(part => part.Length == 2 || (part.Length == 3 && char.IsDigit(part[0]))) ?? "";
        var script = parts.Skip(1).FirstOrDefault(part => part.Length == 4) ?? "";
        if (parts[0] == "zh" && script.Length == 0)
            script = region is "tw" or "hk" or "mo" ? "hant" : "hans";
        return (parts[0], script, region);
    }

    internal static async Task<IReadOnlyList<OCRTextObservation>> RecognizeAsync(BitmapSource image,
        IReadOnlyList<string> preferred, bool fast, CancellationToken token)
    {
        var installed = OcrEngine.AvailableRecognizerLanguages;
        var languages = SelectRecognitionLanguages(preferred, installed.Select(language => language.LanguageTag).ToArray(),
            includeEnglishOnly: true);
        // WinRT recognizes one language per pass. Prefer the user's script, and try
        // their Windows profile (or English) if the first pass was empty or timed out.
        var tags = fast ? languages.Skip(1) : languages;
        OcrEngine? engine = tags.Select(tag => OcrEngine.TryCreateFromLanguage(new Language(tag))).FirstOrDefault(ocr => ocr != null);
        engine ??= OcrEngine.TryCreateFromUserProfileLanguages();
        if (engine == null)
            throw new InvalidOperationException(L("No text found in selection."));

        var limit = fast ? Math.Min(1600, (int)OcrEngine.MaxImageDimension) : (int)OcrEngine.MaxImageDimension;
        var scale = Math.Min(1.0, (double)limit / Math.Max(image.PixelWidth, image.PixelHeight));
        var input = scale < 1 ? BitmapUtil.Resize(image, (int)Math.Round(image.PixelWidth * scale),
            (int)Math.Round(image.PixelHeight * scale)) : image;
        using var bitmap = CreateSoftwareBitmap(input);
        var result = await engine.RecognizeAsync(bitmap).AsTask(token).ConfigureAwait(false);
        var sx = (double)image.PixelWidth / input.PixelWidth;
        var sy = (double)image.PixelHeight / input.PixelHeight;
        var lines = new List<OCRTextObservation>();
        foreach (var line in result.Lines)
        {
            if (string.IsNullOrWhiteSpace(line.Text)) continue;
            var words = new List<OCRWord>();
            var bounds = Rect.Empty;
            var offset = 0;
            foreach (var word in line.Words)
            {
                var box = word.BoundingRect;
                var rect = new Rect(box.X * sx, box.Y * sy, box.Width * sx, box.Height * sy);
                bounds.Union(rect);
                var start = line.Text.IndexOf(word.Text, offset, StringComparison.Ordinal);
                if (start < 0) continue;
                words.Add(new OCRWord(word.Text, start, rect));
                offset = start + word.Text.Length;
            }
            lines.Add(new OCRTextObservation(line.Text, bounds, words));
        }
        return lines;
    }

    internal static SoftwareBitmap CreateSoftwareBitmap(BitmapSource input)
    {
        var pixels = BitmapUtil.GetBgraPixels(input, out _);
        for (int i = 0; i < pixels.Length; i += 4)
        {
            var alpha = pixels[i + 3];
            if (alpha == 255) continue;
            for (int channel = 0; channel < 3; channel++)
                pixels[i + channel] = (byte)(255 - ((255 - pixels[i + channel]) * alpha + 127) / 255);
            pixels[i + 3] = 255;
        }
        return SoftwareBitmap.CreateCopyFromBuffer(pixels.AsBuffer(), BitmapPixelFormat.Bgra8,
            input.PixelWidth, input.PixelHeight, BitmapAlphaMode.Ignore);
    }

    public static IReadOnlyList<QRCodePayload> DetectQRCodes(BitmapSource cgImage)
    {
        try
        {
            var source = cgImage.Format == PixelFormats.Gray8 ? cgImage :
                new FormatConvertedBitmap(cgImage, PixelFormats.Gray8, null, 0);
            int width = source.PixelWidth, height = source.PixelHeight;
            var pixels = new byte[checked(width * height)];
            source.CopyPixels(pixels, width, 0);
            var reader = new BarcodeReaderGeneric { AutoRotate = true };
            reader.Options.PossibleFormats = [BarcodeFormat.QR_CODE];
            reader.Options.TryHarder = true;
            reader.Options.TryInverted = true;
            var luminance = new RGBLuminanceSource(pixels, width, height, RGBLuminanceSource.BitmapFormat.Gray8);
            var codes = (reader.DecodeMultiple(luminance) ?? []).Select(result =>
            {
                var points = result.ResultPoints ?? [];
                Rect? bounds = points.Length > 0 ? new Rect(
                    new Point(points.Min(p => p.X), points.Min(p => p.Y)),
                    new Point(points.Max(p => p.X), points.Max(p => p.Y))) : null;
                return new QRCodePayload(result.Text.Trim(), bounds);
            });
            return DetectNativeQRCodes(pixels, width, height).Concat(codes)
                .Where(code => code.Value.Length > 0).DistinctBy(code => code.Value).ToArray();
        }
        catch (Exception error)
        {
            Log.Debug($"Barcode detection failed: {error.GetType().Name}");
            return [];
        }
    }

    private static List<QRCodePayload> DetectNativeQRCodes(byte[] pixels, int width, int height)
    {
        var codes = new List<QRCodePayload>();
        try
        {
            EnsureMicroQrNativeLibrary();
            using var reader = new ZXingCpp.BarcodeReader
            {
                Formats = new ZXingCpp.BarcodeFormats(ZXingCpp.BarcodeFormat.QRCode, ZXingCpp.BarcodeFormat.MicroQRCode),
            };
            foreach (var code in reader.Read(pixels, width, height, ZXingCpp.ImageFormat.Lum, width))
            {
                using (code)
                {
                    if (!code.IsValid) continue;
                    var position = code.Position;
                    var points = new[] { position.TopLeft, position.TopRight, position.BottomLeft, position.BottomRight };
                    codes.Add(new QRCodePayload(code.Text.Trim(), new Rect(
                        new Point(points.Min(p => p.X), points.Min(p => p.Y)),
                        new Point(points.Max(p => p.X), points.Max(p => p.Y)))));
                }
            }
        }
        catch (Exception error)
        {
            Log.Debug($"Native QR detection failed: {error.GetType().Name}");
        }
        return codes;
    }

    internal static void EnsureMicroQrNativeLibrary() => _ = MicroQrNativeLibrary.Value;

    internal static BitmapSource? CropSelection(BitmapSource image, Rect selection, Rect draw, out Rect region)
    {
        region = Rect.Intersect(selection, draw);
        if (region.IsEmpty || region.Width <= 0 || region.Height <= 0) return null;
        var sx = image.PixelWidth / draw.Width;
        var sy = image.PixelHeight / draw.Height;
        int left = (int)Math.Floor((region.Left - draw.Left) * sx);
        int top = (int)Math.Floor((region.Top - draw.Top) * sy);
        int right = Math.Min(image.PixelWidth, (int)Math.Ceiling((region.Right - draw.Left) * sx));
        int bottom = Math.Min(image.PixelHeight, (int)Math.Ceiling((region.Bottom - draw.Top) * sy));
        region = new Rect(draw.Left + left / sx, draw.Top + top / sy, (right - left) / sx, (bottom - top) / sy);
        return BitmapUtil.Crop(image, new Int32Rect(left, top, right - left, bottom - top));
    }

    /// <summary>Maps a rectangle from top-left source pixels into a caller's top-left view rectangle.</summary>
    public static Rect MapBox(Rect box, BitmapSource image, Rect region) => box.IsEmpty ? Rect.Empty : new Rect(
        region.Left + box.Left / image.PixelWidth * region.Width, region.Top + box.Top / image.PixelHeight * region.Height,
        box.Width / image.PixelWidth * region.Width, box.Height / image.PixelHeight * region.Height);
}
