using System.Numerics;
using Vortice.Direct2D1;
using Vortice.DirectWrite;
using Vortice.Mathematics;
using Vortice.WIC;
using D2DFactoryType = Vortice.Direct2D1.FactoryType;

namespace Winshot;

/// <summary>Renders Segoe UI Emoji color layers for use in WPF HUD controls.</summary>
internal static class ToolbarEmoji
{
    private const int CacheLimit = 512;
    private const double Scale = 2;
    private static readonly Lazy<ID2D1Factory> D2D = new(() => D2D1.D2D1CreateFactory<ID2D1Factory>(D2DFactoryType.MultiThreaded));
    private static readonly Lazy<IDWriteFactory> DirectWrite = new(() => DWrite.DWriteCreateFactory<IDWriteFactory>());
    [ThreadStatic] private static Dictionary<(string Emoji, double Size, Color Tint), BitmapSource?>? images;

    public static double Extent(double size) => Math.Ceiling(size * 1.45);

    public static BitmapSource? Image(string emoji, double size, Color tint)
    {
        var cache = images ??= [];
        var key = (emoji, size, tint);
        if (cache.TryGetValue(key, out var source)) return source;
        if (cache.Count >= CacheLimit) cache.Clear();
        try
        {
            source = Render(emoji, size, tint);
        }
        catch (Exception ex) when (ex is System.Runtime.InteropServices.COMException or SharpGen.Runtime.SharpGenException)
        {
            Log.Debug($"Color glyph rendering failed: {ex.Message}");
        }
        return cache[key] = source;
    }

    private static BitmapSource Render(string emoji, double size, Color tint)
    {
        uint width = (uint)(Extent(size) * Scale);
        using var wic = new IWICImagingFactory();
        using var bitmap = wic.CreateBitmap(width, width, Vortice.WIC.PixelFormat.Format32bppPBGRA, BitmapCreateCacheOption.CacheOnLoad);
        var properties = new RenderTargetProperties(RenderTargetType.Software,
            new Vortice.DCommon.PixelFormat(Vortice.DXGI.Format.B8G8R8A8_UNorm, Vortice.DCommon.AlphaMode.Premultiplied),
            96, 96, RenderTargetUsage.None, FeatureLevel.Default);
        using var target = D2D.Value.CreateWicBitmapRenderTarget(bitmap, properties);
        using var format = DirectWrite.Value.CreateTextFormat("Segoe UI Emoji", (float)(size * Scale));
        format.TextAlignment = Vortice.DirectWrite.TextAlignment.Center;
        format.ParagraphAlignment = ParagraphAlignment.Center;
        format.WordWrapping = WordWrapping.NoWrap;
        using var layout = DirectWrite.Value.CreateTextLayout(emoji, format, width, width);
        using var ink = target.CreateSolidColorBrush(new Color4(tint.R / 255f, tint.G / 255f, tint.B / 255f, tint.A / 255f));
        target.BeginDraw();
        target.Clear(new Color4(0, 0, 0, 0));
        target.DrawTextLayout(Vector2.Zero, layout, ink, DrawTextOptions.EnableColorFont);
        target.EndDraw().CheckError();

        int stride = (int)width * 4;
        byte[] pixels = new byte[stride * width];
        bitmap.CopyPixels((uint)stride, pixels);
        var source = BitmapSource.Create((int)width, (int)width, 96 * Scale, 96 * Scale, PixelFormats.Pbgra32, null, pixels, stride);
        source.Freeze();
        return source;
    }
}
