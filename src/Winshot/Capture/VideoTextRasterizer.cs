using Vortice.Direct2D1;
using Vortice.DirectWrite;
using System.Numerics;
using DWriteTextAlignment = Vortice.DirectWrite.TextAlignment;
using DWriteFontStyle = Vortice.DirectWrite.FontStyle;
using DWriteFontWeight = Vortice.DirectWrite.FontWeight;

namespace Winshot;

public static class VideoTextRasterizer
{
    public readonly record struct Spec(string Text, double FontSize, bool Bold, bool Italic, string FontFamily,
        VideoRGBA TextColor, VideoTextSegment.BackgroundStyle BgStyle, VideoRGBA BgColor, bool OutlineEnabled,
        VideoRGBA OutlineColor, double OutlineWidth, VideoTextAlignment Alignment, int PixelWidth, int PixelHeight, int RenderHeight);

    public static Spec SpecFor(VideoTextSegment segment, int pixelWidth, int pixelHeight, int renderHeight) =>
        new(segment.Text, segment.FontSize, segment.Bold, segment.Italic, segment.FontFamily, segment.TextColor,
            segment.BgStyle, segment.BgColor, segment.OutlineEnabled, segment.OutlineColor, segment.OutlineWidth,
            segment.Alignment, pixelWidth, pixelHeight, renderHeight);

    internal static IDWriteTextLayout Layout(IDWriteFactory factory, string text, double fontSize, double width,
        double height, string fontFamily = "System", bool bold = true, bool italic = false,
        VideoTextAlignment alignment = VideoTextAlignment.Center, bool centerVertically = false)
    {
        string family = string.IsNullOrWhiteSpace(fontFamily) || fontFamily == "System" ? "Segoe UI Variable" : fontFamily;
        using var format = factory.CreateTextFormat(family, bold ? DWriteFontWeight.SemiBold : DWriteFontWeight.Normal,
            italic ? DWriteFontStyle.Italic : DWriteFontStyle.Normal, (float)Math.Max(1, fontSize));
        format.TextAlignment = alignment switch
        {
            VideoTextAlignment.Left => DWriteTextAlignment.Leading,
            VideoTextAlignment.Right => DWriteTextAlignment.Trailing,
            _ => DWriteTextAlignment.Center
        };
        if (centerVertically) format.ParagraphAlignment = ParagraphAlignment.Center;
        return factory.CreateTextLayout(text, format, (float)Math.Max(1, width), (float)Math.Max(1, height));
    }

    internal static void Draw(ID2D1DeviceContext context, IDWriteTextLayout layout, ID2D1SolidColorBrush brush, Point origin,
        VideoRGBA color, double opacity, double outline = 0, VideoRGBA? outlineColor = null)
    {
        var offset = new Vector2((float)origin.X, (float)origin.Y);
        if (outline > 0 && outlineColor is { } stroke)
        {
            brush.Color = VideoSceneRenderer.NativeColor(stroke, opacity);
            // Sample the boundary of a round stroke. Draw the fill last so glyph interiors remain crisp.
            const int samples = 12;
            for (int i = 0; i < samples; i++)
            {
                double angle = i * (Math.PI * 2 / samples);
                context.DrawTextLayout(offset + new Vector2((float)(Math.Cos(angle) * outline),
                    (float)(Math.Sin(angle) * outline)), layout, brush, DrawTextOptions.Clip);
            }
        }
        brush.Color = VideoSceneRenderer.NativeColor(color, opacity);
        context.DrawTextLayout(offset, layout, brush, DrawTextOptions.Clip | DrawTextOptions.EnableColorFont);
    }
}
