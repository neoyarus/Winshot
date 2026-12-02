using System.Globalization;

namespace Winshot;

public static class OutlineTextRenderer
{
    public const double AutoWidthFraction = .09;

    public static double OutlineWidth(double fontSize, double? explicitWidth = null) =>
        explicitWidth is > 0 ? explicitWidth.Value : Math.Max(1, fontSize * AutoWidthFraction);

    public static FormattedText Format(AttributedText text, double width, double fontSize = 20, Color? color = null, double pixelsPerDip = 1)
    {
        var formatted = new FormattedText(text.Text, CultureInfo.CurrentUICulture,
            LanguageManager.Shared.IsRightToLeft ? FlowDirection.RightToLeft : FlowDirection.LeftToRight,
            UIFonts.Typeface(), fontSize, (color ?? Colors.Black).ToBrush(), pixelsPerDip)
        {
            MaxTextWidth = Math.Max(1, width),
            TextAlignment = text.Alignment,
            Trimming = TextTrimming.None
        };
        int offset = 0;
        foreach (var run in text.Runs)
        {
            int length = run.Text.Length;
            if (length == 0)
                continue;
            formatted.SetFontFamily(Font(run.FontFamily), offset, length);
            if (run.FontSize is { } size)
                formatted.SetFontSize(SavedCaptureValidation.Bounded(size, 1, 4096, fontSize), offset, length);
            if (run.Bold)
                formatted.SetFontWeight(FontWeights.Bold, offset, length);
            if (run.Italic)
                formatted.SetFontStyle(FontStyles.Italic, offset, length);
            if (run.Underline || run.Strikethrough)
                formatted.SetTextDecorations(Decorations(run.Underline, run.Strikethrough), offset, length);
            if (run.Foreground is { } foreground)
                formatted.SetForegroundBrush(foreground.ToBrush(), offset, length);
            offset += length;
        }
        return formatted;
    }

    public static BitmapSource RenderImage(AttributedText text, Size size, double inset, Color? outlineColor = null,
        double fontSize = 20, Color? color = null)
    {
        var formatted = Format(text, size.Width - inset * 2, fontSize, color, pixelsPerDip: 2);
        return BitmapUtil.Render(size, 2, dc =>
        {
            var origin = new Point(inset, inset);
            DrawOutline(dc, formatted, origin, outlineColor, fontSize);
            dc.DrawText(formatted, origin);
        });
    }

    internal static void DrawOutline(DrawingContext dc, FormattedText text, Point origin, Color? color, double fontSize)
    {
        if (color is not { } outline)
            return;
        var pen = new Pen(outline.ToBrush(), OutlineWidth(fontSize)) { LineJoin = PenLineJoin.Round };
        pen.Freeze();
        dc.DrawGeometry(null, pen, text.BuildGeometry(origin));
    }

    internal static FontFamily Font(string? family) => family is null or "" or "System" || family.StartsWith('.')
        ? UIFonts.System : new FontFamily(family);

    internal static TextDecorationCollection Decorations(bool underline, bool strikethrough)
    {
        var decorations = new TextDecorationCollection();
        if (underline)
            decorations.Add(TextDecorations.Underline[0]);
        if (strikethrough)
            decorations.Add(TextDecorations.Strikethrough[0]);
        decorations.Freeze();
        return decorations;
    }
}
