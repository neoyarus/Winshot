using System.Runtime.InteropServices;

namespace Winshot;

/// <summary>
/// Common bitmap operations (NSImage / CGImage helpers). All results are frozen and safe to pass across threads.
/// Pixel buffers are BGRA (Pbgra32 = premultiplied). WPF bitmaps carry DPI: <c>DpiX = 96 × scale</c>, so
/// <c>bitmap.Width</c> (DIPs) = PixelWidth / scale — the NSImage "size in points" equivalent.
/// </summary>
public static class BitmapUtil
{
    /// <summary>Crops a pixel rect (clamped to bounds). Keeps the source DPI.</summary>
    public static BitmapSource Crop(BitmapSource src, Int32Rect pixels)
    {
        int x = Math.Clamp(pixels.X, 0, src.PixelWidth), y = Math.Clamp(pixels.Y, 0, src.PixelHeight);
        int w = Math.Clamp(pixels.Width, 0, src.PixelWidth - x), h = Math.Clamp(pixels.Height, 0, src.PixelHeight - y);
        if (w <= 0 || h <= 0) return Empty(1, 1, src.DpiX);
        var c = new CroppedBitmap(src, new Int32Rect(x, y, w, h));
        return Materialize(c);
    }

    /// <summary>Copies a lazily-evaluated BitmapSource chain into a concrete frozen bitmap.</summary>
    public static BitmapSource Materialize(BitmapSource src, PixelFormat? format = null)
    {
        var fmt = format ?? (src.Format == PixelFormats.Bgr32 || src.Format == PixelFormats.Bgra32 || src.Format == PixelFormats.Pbgra32 ? src.Format : PixelFormats.Pbgra32);
        BitmapSource s = src.Format == fmt ? src : new FormatConvertedBitmap(src, fmt, null, 0);
        int stride = s.PixelWidth * 4;
        var buf = new byte[stride * s.PixelHeight];
        s.CopyPixels(buf, stride, 0);
        var result = BitmapSource.Create(s.PixelWidth, s.PixelHeight, src.DpiX, src.DpiY, fmt, null, buf, stride);
        result.Freeze();
        return result;
    }

    /// <summary>Scales to an exact pixel size (high quality). DPI preserved unless given.</summary>
    public static BitmapSource Resize(BitmapSource src, int pixelWidth, int pixelHeight, double? dpi = null)
    {
        pixelWidth = Math.Max(1, pixelWidth); pixelHeight = Math.Max(1, pixelHeight);
        var dv = new DrawingVisual();
        RenderOptions.SetBitmapScalingMode(dv, BitmapScalingMode.HighQuality);
        using (var dc = dv.RenderOpen()) dc.DrawImage(src, new Rect(0, 0, pixelWidth, pixelHeight));
        var rtb = new RenderTargetBitmap(pixelWidth, pixelHeight, 96, 96, PixelFormats.Pbgra32);
        rtb.Render(dv);
        var d = dpi ?? src.DpiX;
        return WithDpi(rtb, d);
    }

    /// <summary>Re-tags a bitmap with a DPI (e.g. 96 for a "1x" export) without resampling.</summary>
    public static BitmapSource WithDpi(BitmapSource src, double dpi)
    {
        var s = src.Format == PixelFormats.Pbgra32 || src.Format == PixelFormats.Bgra32 || src.Format == PixelFormats.Bgr32
            ? src : new FormatConvertedBitmap(src, PixelFormats.Pbgra32, null, 0);
        int stride = s.PixelWidth * 4;
        var buf = new byte[stride * s.PixelHeight];
        s.CopyPixels(buf, stride, 0);
        var r = BitmapSource.Create(s.PixelWidth, s.PixelHeight, dpi, dpi, s.Format, null, buf, stride);
        r.Freeze();
        return r;
    }

    /// <summary>Scale factor (pixels per DIP) encoded in the bitmap's DPI.</summary>
    public static double ScaleOf(BitmapSource src) => src.DpiX > 0 ? src.DpiX / 96.0 : 1.0;

    /// <summary>Size in DIPs ("points").</summary>
    public static Size PointSize(BitmapSource src) => new(src.PixelWidth / ScaleOf(src), src.PixelHeight / ScaleOf(src));

    /// <summary>Renders a drawing callback into a bitmap of <paramref name="pointSize"/> at <paramref name="scale"/>.</summary>
    public static BitmapSource Render(Size pointSize, double scale, Action<DrawingContext> draw)
    {
        int pw = Math.Max(1, (int)Math.Round(pointSize.Width * scale)), ph = Math.Max(1, (int)Math.Round(pointSize.Height * scale));
        var dv = new DrawingVisual();
        RenderOptions.SetBitmapScalingMode(dv, BitmapScalingMode.HighQuality);
        using (var dc = dv.RenderOpen()) draw(dc);
        var rtb = new RenderTargetBitmap(pw, ph, 96 * scale, 96 * scale, PixelFormats.Pbgra32);
        rtb.Render(dv);
        rtb.Freeze();
        return rtb;
    }

    public static BitmapSource Empty(int w, int h, double dpi = 96)
    {
        var buf = new byte[w * h * 4];
        var b = BitmapSource.Create(w, h, dpi, dpi, PixelFormats.Pbgra32, null, buf, w * 4);
        b.Freeze();
        return b;
    }

    /// <summary>Raw BGRA pixels (straight alpha) — for pixel analysis (stitching, sampling, OCR prep).</summary>
    public static byte[] GetBgraPixels(BitmapSource src, out int stride)
    {
        var s = src.Format == PixelFormats.Bgra32 ? src : new FormatConvertedBitmap(src, PixelFormats.Bgra32, null, 0);
        stride = s.PixelWidth * 4;
        var buf = new byte[stride * s.PixelHeight];
        s.CopyPixels(buf, stride, 0);
        return buf;
    }

    public static BitmapSource FromBgraPixels(byte[] pixels, int width, int height, double dpi = 96, bool premultiplied = false)
    {
        var b = BitmapSource.Create(width, height, dpi, dpi, premultiplied ? PixelFormats.Pbgra32 : PixelFormats.Bgra32, null, pixels, width * 4);
        b.Freeze();
        return b;
    }

    public static Color PixelAt(BitmapSource src, int x, int y)
    {
        if (x < 0 || y < 0 || x >= src.PixelWidth || y >= src.PixelHeight) return Colors.Transparent;
        var s = src.Format == PixelFormats.Bgra32 ? src : new FormatConvertedBitmap(src, PixelFormats.Bgra32, null, 0);
        var px = new byte[4];
        s.CopyPixels(new Int32Rect(x, y, 1, 1), px, 4, 0);
        return Color.FromArgb(px[3], px[2], px[1], px[0]);
    }

    public static BitmapSource Load(string path)
    {
        using var fs = File.OpenRead(path);
        var dec = BitmapDecoder.Create(fs, BitmapCreateOptions.PreservePixelFormat | BitmapCreateOptions.IgnoreColorProfile, BitmapCacheOption.OnLoad);
        return Detached(dec.Frames[0]);
    }

    public static BitmapSource? TryLoad(string path)
    {
        try { return Load(path); } catch (Exception ex) { Log.Error($"Image load failed: {path}", ex); return null; }
    }

    public static BitmapSource LoadFromBytes(byte[] data)
    {
        using var ms = new MemoryStream(data);
        var dec = BitmapDecoder.Create(ms, BitmapCreateOptions.PreservePixelFormat | BitmapCreateOptions.IgnoreColorProfile, BitmapCacheOption.OnLoad);
        return Detached(dec.Frames[0]);
    }

    /// <summary>
    /// A decoded frame keeps its decoder, which stays with the thread that decoded it even once the frame is frozen:
    /// encoding the frame on another thread (history saves run on a worker) throws "The calling thread cannot access
    /// this object because a different thread owns it." Copy the pixels into a bitmap of their own.
    /// </summary>
    public static BitmapSource Detached(BitmapSource source)
    {
        if (source is not BitmapFrame) return source.IsFrozen ? source : Materialize(source);
        try
        {
            int stride = checked((source.PixelWidth * source.Format.BitsPerPixel + 7) / 8);
            var pixels = new byte[checked(stride * source.PixelHeight)];
            source.CopyPixels(pixels, stride, 0);
            var copy = BitmapSource.Create(source.PixelWidth, source.PixelHeight, source.DpiX, source.DpiY,
                source.Format, source.Palette, pixels, stride);
            copy.Freeze();
            return copy;
        }
        catch (Exception ex) when (ex is ArgumentException or NotSupportedException)
        {
            return Materialize(source);
        }
    }

    public static byte[] EncodePng(BitmapSource src)
    {
        var enc = new PngBitmapEncoder();
        enc.Frames.Add(BitmapFrame.Create(src));
        using var ms = new MemoryStream();
        enc.Save(ms);
        return ms.ToArray();
    }

    /// <summary>Loads an image resource packaged with the app (Resources/Images/*).</summary>
    public static BitmapSource AppResource(string fileName)
    {
        var uri = new Uri($"pack://application:,,,/Resources/Images/{fileName}", UriKind.Absolute);
        var img = new BitmapImage();
        img.BeginInit();
        img.UriSource = uri;
        img.CacheOption = BitmapCacheOption.OnLoad;
        img.EndInit();
        img.Freeze();
        return img;
    }
}

/// <summary>macOS system fonts → Windows system fonts (SF Pro → Segoe UI Variable, SF Mono → Cascadia Mono).</summary>
public static class UIFonts
{
    private static readonly Lazy<FontFamily> _system = new(() => Pick("Segoe UI Variable Text", "Segoe UI"));
    private static readonly Lazy<FontFamily> _display = new(() => Pick("Segoe UI Variable Display", "Segoe UI"));
    private static readonly Lazy<FontFamily> _mono = new(() => Pick("Cascadia Mono", "Consolas"));
    private static readonly Lazy<FontFamily> _emoji = new(() => Pick("Segoe UI Emoji", "Segoe UI Symbol"));

    /// <summary>NSFont.systemFont (text sizes).</summary>
    public static FontFamily System => _system.Value;
    /// <summary>Large display sizes (≥ 20pt).</summary>
    public static FontFamily Display => _display.Value;
    /// <summary>NSFont.monospacedSystemFont / monospacedDigitSystemFont.</summary>
    public static FontFamily Monospaced => _mono.Value;
    /// <summary>Apple Color Emoji → Segoe UI Emoji.</summary>
    public static FontFamily Emoji => _emoji.Value;

    public static Typeface Typeface(double weight = 400, bool italic = false, bool mono = false) =>
        new(mono ? Monospaced : System, italic ? FontStyles.Italic : FontStyles.Normal, FontWeight.FromOpenTypeWeight((int)Math.Clamp(weight, 1, 999)), FontStretches.Normal);

    /// <summary>NSFont.Weight → OpenType weight.</summary>
    public static class Weight
    {
        public const double UltraLight = 100, Thin = 200, Light = 300, Regular = 400, Medium = 500, Semibold = 600, Bold = 700, Heavy = 800, Black = 900;
    }

    /// <summary>Text layout helper (NSAttributedString.draw / size()).</summary>
    public static FormattedText Text(string text, double size, Color color, double weight = 400, bool mono = false, double pixelsPerDip = 1.0, bool italic = false)
    {
        return new FormattedText(text ?? "", global::System.Globalization.CultureInfo.CurrentUICulture,
            LanguageManager.Shared.IsRightToLeft ? FlowDirection.RightToLeft : FlowDirection.LeftToRight,
            Typeface(weight, italic, mono), size, color.ToBrush(), pixelsPerDip);
    }

    private static FontFamily Pick(params string[] names)
    {
        foreach (var n in names)
        {
            if (Fonts.SystemFontFamilies.Any(f => string.Equals(f.Source, n, StringComparison.OrdinalIgnoreCase)))
                return new FontFamily(n);
        }
        return new FontFamily(names[^1]);
    }
}
