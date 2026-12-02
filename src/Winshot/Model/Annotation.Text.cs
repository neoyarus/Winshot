namespace Winshot;

public partial class Annotation
{
    private const double TextInset = 4;

    private void DrawText(DrawingContext dc)
    {
        if (TextDrawRect.IsZeroSize)
            return;
        var pill = TextDrawRect.InsetBy(-TextInset, -TextInset);
        if (TextBgColor is not null || TextOutlineColor is not null)
            dc.DrawRoundedRectangle(TextBgColor?.ToBrush(),
                TextOutlineColor is { } outline ? Stroke(outline, 2) : null, pill, 4, 4);
        if (TextImage is { } image)
            dc.DrawImage(image, TextDrawRect);
        else if (AttributedText is not null || !string.IsNullOrEmpty(Text))
        {
            var richText = AttributedText ?? TextWithCurrentStyle();
            var formatted = OutlineTextRenderer.Format(richText, TextDrawRect.Width - 2 * TextInset, FontSize, Color);
            var origin = TextDrawRect.TopLeft + new Vector(TextInset, TextInset);
            dc.PushClip(new RectangleGeometry(TextDrawRect));
            OutlineTextRenderer.DrawOutline(dc, formatted, origin, TextGlyphStrokeColor, FontSize);
            dc.DrawText(formatted, origin);
            dc.Pop();
        }
    }

    public bool ReRenderTextImage() => ReRenderTextImage(applyFormatting: true);

    private bool ReRenderTextImage(bool applyFormatting)
    {
        if (Tool != AnnotationTool.Text || TextDrawRect.IsEmpty ||
            !SavedCaptureValidation.CanRenderText(TextDrawRect.Size))
            return false;

        var value = AttributedText;
        if (value is null)
        {
            if (string.IsNullOrEmpty(Text))
                return false;
            value = TextWithCurrentStyle();
        }
        else if (applyFormatting)
        {
            value = new AttributedText(value.Runs.Select(run => run with
            {
                FontFamily = FontFamilyName, FontSize = FontSize, Bold = IsBold, Italic = IsItalic,
                Underline = IsUnderline, Strikethrough = IsStrikethrough
            }), TextAlignment);
        }

        var measure = OutlineTextRenderer.Format(value, TextDrawRect.Width - 2 * TextInset, FontSize, Color, pixelsPerDip: 2);
        double height = Math.Max(TextDrawRect.Height, Math.Ceiling(measure.Height) + 2 * TextInset);
        var size = new Size(TextDrawRect.Width, height);
        if (!SavedCaptureValidation.CanRenderText(size))
            return false;

        TextImage = OutlineTextRenderer.RenderImage(value, size, TextInset, TextGlyphStrokeColor, FontSize, Color);
        AttributedText = value;
        if (TextDrawRect.Height != height)
        {
            TextDrawRect = new Rect(TextDrawRect.TopLeft, size);
            StartPoint = TextDrawRect.TopLeft;
            EndPoint = TextDrawRect.BottomRight;
        }
        OutlineGlowImage = null;
        return true;
    }

    private AttributedText TextWithCurrentStyle() => new(
        [new AttributedTextRun(Text ?? "", FontFamilyName, FontSize, IsBold, IsItalic, IsUnderline, IsStrikethrough, Color)], TextAlignment);
}
