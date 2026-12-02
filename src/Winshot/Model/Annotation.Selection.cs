namespace Winshot;

public partial class Annotation
{
    public void DrawSelectionHighlight(DrawingContext dc, Color accent, double scale, bool isResizing = false)
    {
        var bounds = BoundingRect;
        if (isResizing)
        {
            if (Tool == AnnotationTool.Number)
                return;
            var rect = bounds.InsetBy(-2, -2);
            var pen = Stroke(accent.WithAlpha(.5), 2);
            if (Tool == AnnotationTool.Loupe)
                dc.DrawGeometry(null, pen, new EllipseGeometry(rect));
            else
                dc.DrawRoundedRectangle(null, pen, rect, 2, 2);
            return;
        }

        if (Tool is AnnotationTool.Pencil or AnnotationTool.Marker && Points is { Count: > 0 } points)
        {
            bounds = new Rect(points[0], points[0]);
            foreach (var p in points)
                bounds.Union(p);
        }
        double effectiveStroke = Tool == AnnotationTool.Marker ? StrokeWidth * 6 : Tool == AnnotationTool.Loupe ? 4 : StrokeWidth;
        double padding = effectiveStroke + 23;
        var cacheBounds = bounds.InsetBy(-padding, -padding);
        if (cacheBounds.IsZeroSize || !double.IsFinite(scale) || scale <= 0 ||
            cacheBounds.Width * scale >= 8000 || cacheBounds.Height * scale >= 8000)
            return;

        if (OutlineGlowImage is null || OutlineGlowRect != cacheBounds ||
            Math.Abs(BitmapUtil.ScaleOf(OutlineGlowImage) - scale) > .001)
        {
            var source = BitmapUtil.Render(cacheBounds.Size, scale, context =>
            {
                context.PushTransform(new TranslateTransform(-cacheBounds.X, -cacheBounds.Y));
                if (Tool == AnnotationTool.Loupe)
                    context.DrawGeometry(Brushes.Black, null, new EllipseGeometry(LoupeLensSquareRect));
                else
                    Draw(context, scale, includeRotation: false);
                context.Pop();
            });
            OutlineGlowImage = RenderGlow(source, accent, Math.Max(1, (int)Math.Round(3 * scale)));
            OutlineGlowRect = cacheBounds;
        }

        dc.PushOpacity(.55);
        bool rotated = Rotation != 0 && SupportsRotation;
        if (rotated)
        {
            var center = Center(BoundingRect);
            dc.PushTransform(new RotateTransform(Rotation * 180 / Math.PI, center.X, center.Y));
        }
        dc.DrawImage(OutlineGlowImage, OutlineGlowRect);
        if (rotated)
            dc.Pop();
        dc.Pop();
    }

    private static BitmapSource RenderGlow(BitmapSource source, Color accent, int radius)
    {
        int width = source.PixelWidth, height = source.PixelHeight;
        var pixels = new byte[width * height * 4];
        source.CopyPixels(pixels, width * 4, 0);
        var alpha = new byte[width * height];

        // Cache only the expanded alpha outside the original annotation.
        // The distance table shortens each horizontal scan to a circular kernel.
        var reach = new int[radius * 2 + 1];
        for (int dy = -radius; dy <= radius; dy++)
            reach[dy + radius] = (int)Math.Sqrt(radius * radius - dy * dy);
        Parallel.For(0, height, y =>
        {
            for (int x = 0; x < width; x++)
            {
                int i = y * width + x;
                int original = pixels[i * 4 + 3];
                if (original == 255)
                    continue;
                byte strongest = 0;
                for (int dy = Math.Max(-radius, -y); dy <= Math.Min(radius, height - y - 1) && strongest < 255; dy++)
                {
                    int dx = reach[dy + radius], row = (y + dy) * width;
                    for (int xx = Math.Max(x - dx, 0); xx <= Math.Min(width - 1, x + dx) && strongest < 255; xx++)
                        strongest = Math.Max(strongest, pixels[(row + xx) * 4 + 3]);
                }
                alpha[i] = (byte)(strongest * (255 - original) / 255 * accent.A / 255);
            }
        });
        Parallel.For(0, alpha.Length, i =>
        {
            int offset = i * 4;
            pixels[offset] = accent.B;
            pixels[offset + 1] = accent.G;
            pixels[offset + 2] = accent.R;
            pixels[offset + 3] = alpha[i];
        });
        return BitmapUtil.FromBgraPixels(pixels, width, height, source.DpiX);
    }
}
