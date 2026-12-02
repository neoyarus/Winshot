using Vector3 = System.Numerics.Vector3;

namespace Winshot;

public partial class Annotation
{
    public const double LoupeOutlineWidth = 4;

    private static readonly LinearGradientBrush LoupeRing = CreateLoupeRing();
    private static readonly Dictionary<int, (BitmapSource Outer, BitmapSource Inner)> LoupeShadows = [];

    public void BakePixelate()
    {
        if (Tool is not (AnnotationTool.Pixelate or AnnotationTool.Blur) || BakedBlurNSImage is not null)
            return;
        if (Tool == AnnotationTool.Blur)
            CensorMode = CensorMode.Blur;

        var bounds = BoundingRect;
        if (!SavedCaptureValidation.CanRenderText(bounds.Size))
            return;
        if (CensorMode == CensorMode.Solid)
        {
            BakedBlurNSImage = BitmapUtil.FromBgraPixels([Color.B, Color.G, Color.R, Color.A], 1, 1);
            return;
        }
        if (SourceImage is null || SourceImageBounds.IsZeroSize)
            return;

        BakedBlurNSImage = CensorMode switch
        {
            CensorMode.Erase => BakeErase(bounds),
            CensorMode.Blur => BakeBlur(bounds),
            _ => BakeMosaic(bounds)
        };
    }

    private BitmapSource BakeBlur(Rect bounds)
    {
        var region = RenderSourceRegion(bounds, 1);
        double radius = Math.Max(10, Math.Min(region.PixelWidth, region.PixelHeight) * .03);
        return ModelGaussianBlur.Apply(region, radius);
    }

    private BitmapSource BakeMosaic(Rect bounds)
    {
        var region = RenderSourceRegion(bounds, 1);
        int tinyWidth = Math.Max(1, region.PixelWidth / 8), tinyHeight = Math.Max(1, region.PixelHeight / 8);
        var intermediate = BitmapUtil.Resize(region, tinyWidth, tinyHeight);
        var small = BitmapUtil.Resize(intermediate, Math.Max(1, tinyWidth / 2), Math.Max(1, tinyHeight / 2));
        var pixels = BitmapUtil.GetBgraPixels(small, out int stride);
        int width = Math.Max(1, (int)(bounds.Width * 2)), height = Math.Max(1, (int)(bounds.Height * 2));
        var output = new byte[width * height * 4];
        Parallel.For(0, height, y =>
        {
            int sourceRow = Math.Min(small.PixelHeight - 1, (int)((y + .5) * small.PixelHeight / height)) * stride;
            for (int x = 0; x < width; x++)
            {
                int sourceX = Math.Min(small.PixelWidth - 1, (int)((x + .5) * small.PixelWidth / width));
                pixels.AsSpan(sourceRow + sourceX * 4, 4).CopyTo(output.AsSpan((y * width + x) * 4, 4));
            }
        });
        return BitmapUtil.FromBgraPixels(output, width, height, 192);
    }

    private BitmapSource BakeErase(Rect bounds)
    {
        const int pad = 4, samples = 3;
        // Sample directly from the screenshot and clamp the sampling positions
        // to its edge when the erase rectangle abuts the canvas.
        int width = Math.Max(1, (int)Math.Round(bounds.Width));
        int height = Math.Max(1, (int)Math.Round(bounds.Height));
        var image = SourceImage!;
        var sourceBounds = SourceImageBounds;
        double sx = image.PixelWidth / sourceBounds.Width;
        double sy = image.PixelHeight / sourceBounds.Height;
        var sampleRegion = bounds.InsetBy(-pad, -pad);
        int leftPixel = (int)Math.Clamp(Math.Floor((sampleRegion.Left - sourceBounds.Left) * sx), 0, image.PixelWidth - 1);
        int topPixel = (int)Math.Clamp(Math.Floor((sampleRegion.Top - sourceBounds.Top) * sy), 0, image.PixelHeight - 1);
        int rightPixel = (int)Math.Clamp(Math.Ceiling((sampleRegion.Right - sourceBounds.Left) * sx), leftPixel + 1, image.PixelWidth);
        int bottomPixel = (int)Math.Clamp(Math.Ceiling((sampleRegion.Bottom - sourceBounds.Top) * sy), topPixel + 1, image.PixelHeight);
        var crop = BitmapUtil.Crop(image, new Int32Rect(leftPixel, topPixel, rightPixel - leftPixel, bottomPixel - topPixel));
        var pixels = BitmapUtil.GetBgraPixels(crop, out int stride);

        Vector3 Sample(double x, double y)
        {
            int ix = (int)Math.Clamp(Math.Floor((x - sourceBounds.Left) * sx - leftPixel), 0, crop.PixelWidth - 1);
            int iy = (int)Math.Clamp(Math.Floor((y - sourceBounds.Top) * sy - topPixel), 0, crop.PixelHeight - 1);
            int offset = iy * stride + ix * 4;
            return new(pixels[offset], pixels[offset + 1], pixels[offset + 2]);
        }

        // An edge adjacent to the screenshot boundary has no exterior pixels.
        // Reuse the opposite edge in that direction rather than sample the material being erased.
        bool hasLeft = bounds.Left > sourceBounds.Left, hasRight = bounds.Right < sourceBounds.Right;
        bool hasTop = bounds.Top > sourceBounds.Top, hasBottom = bounds.Bottom < sourceBounds.Bottom;
        if (!hasLeft && !hasRight && !hasTop && !hasBottom)
            return BitmapUtil.FromBgraPixels([0, 0, 0, 255], 1, 1);
        var horizontal = new (Vector3 First, Vector3 Last)[height];
        var vertical = new (Vector3 First, Vector3 Last)[width];
        for (int y = 0; y < height; y++)
        {
            double cy = bounds.Top + (y + .5) * bounds.Height / height;
            Vector3 first = default, last = default;
            for (int d = 1; d <= samples; d++)
            {
                first += Sample(bounds.Left - d + .5, cy);
                last += Sample(bounds.Right + d - .5, cy);
            }
            horizontal[y] = ((hasLeft ? first : last) / samples, (hasRight ? last : first) / samples);
        }
        for (int x = 0; x < width; x++)
        {
            double cx = bounds.Left + (x + .5) * bounds.Width / width;
            Vector3 first = default, last = default;
            for (int d = 1; d <= samples; d++)
            {
                first += Sample(cx, bounds.Top - d + .5);
                last += Sample(cx, bounds.Bottom + d - .5);
            }
            vertical[x] = ((hasTop ? first : last) / samples, (hasBottom ? last : first) / samples);
        }

        var output = new byte[width * height * 4];
        Parallel.For(0, height, y =>
        {
            var (left, right) = horizontal[y];
            float ty = (float)y / Math.Max(1, height - 1);
            for (int x = 0; x < width; x++)
            {
                var (top, bottom) = vertical[x];
                float tx = (float)x / Math.Max(1, width - 1);
                var horizontalColor = Vector3.Lerp(left, right, tx);
                var verticalColor = Vector3.Lerp(top, bottom, ty);
                var color = !hasLeft && !hasRight ? verticalColor
                    : !hasTop && !hasBottom ? horizontalColor : (horizontalColor + verticalColor) * .5f;
                int offset = (y * width + x) * 4;
                output[offset] = (byte)Math.Clamp(color.X, 0, 255);
                output[offset + 1] = (byte)Math.Clamp(color.Y, 0, 255);
                output[offset + 2] = (byte)Math.Clamp(color.Z, 0, 255);
                output[offset + 3] = 255;
            }
        });
        return BitmapUtil.FromBgraPixels(output, width, height);
    }

    private BitmapSource RenderSourceRegion(Rect region, double scale) => BitmapUtil.Render(region.Size, scale, dc =>
        dc.DrawImage(SourceImage!, SourceImageBounds.OffsetBy(-region.X, -region.Y)));

    private void DrawCensor(DrawingContext dc)
    {
        var bounds = BoundingRect;
        if (bounds.Width <= 4 || bounds.Height <= 4)
            return;
        if (BakedBlurNSImage is { } baked)
        {
            dc.PushClip(new RectangleGeometry(bounds));
            if (Tool == AnnotationTool.Pixelate && CensorMode == CensorMode.Pixelate)
                DrawNearestImage(dc, baked, bounds);
            else
                dc.DrawImage(baked, bounds);
            dc.Pop();
            return;
        }

        var mode = Tool == AnnotationTool.Blur ? CensorMode.Blur : CensorMode;
        if (mode == CensorMode.Solid)
        {
            dc.DrawRectangle(Color.ToBrush(), null, bounds);
            return;
        }
        Color fill = mode switch
        {
            CensorMode.Blur => Colors.White.WithAlpha(.35),
            CensorMode.Erase => ColorExtensions.White(.5, .2),
            _ => Colors.Black.WithAlpha(.3)
        };
        dc.DrawRectangle(fill.ToBrush(), PreviewBorder(mode == CensorMode.Blur ? .7 : .5, true), bounds);
    }

    public Rect LoupeLensSquareRect
    {
        get
        {
            var bounds = BoundingRect;
            return Around(Center(bounds), Math.Min(bounds.Width, bounds.Height) / 2);
        }
    }

    public void SyncLoupeSourceToMagnification()
    {
        if (LoupeSourceRect is { } source)
            LoupeSourceRect = Around(Center(source), LoupeLensSquareRect.Width / Math.Max(1.1, LoupeMagnification) / 2);
    }

    private Rect LoupeSample(Rect lens) =>
        Around(LoupeSourceRect is { } source ? Center(source) : Center(lens), lens.Width / Math.Max(1.1, LoupeMagnification) / 2);

    public void BakeLoupe()
    {
        if (Tool != AnnotationTool.Loupe || SourceImage is null || SourceImageBounds.IsZeroSize)
            return;
        var lens = LoupeLensSquareRect;
        if (!SavedCaptureValidation.CanRenderText(lens.Size))
            return;
        BakedBlurNSImage = BitmapUtil.Render(lens.Size, 2, dc =>
            DrawLoupeSample(dc, new Rect(new Point(), lens.Size), LoupeSample(lens)));
    }

    private void DrawLoupeSample(DrawingContext dc, Rect lens, Rect sample)
    {
        if (SourceImage is null || SourceImageBounds.IsZeroSize || sample.IsZeroSize || lens.IsZeroSize)
            return;
        double scale = lens.Width / sample.Width;
        var source = SourceImageBounds;
        DrawNearestImage(dc, SourceImage, new Rect(lens.X + (source.X - sample.X) * scale, lens.Y + (source.Y - sample.Y) * scale,
            source.Width * scale, source.Height * scale));
    }

    private void DrawLoupe(DrawingContext dc)
    {
        var lens = LoupeLensSquareRect;
        double radius = lens.Width / 2;
        if (radius <= 0)
            return;
        var center = Center(lens);
        var ringColor = OutlineColor ?? MacColors.SystemRed;
        if (LoupeSourceRect is { Width: > 0, Height: > 0 } source)
        {
            var origin = Center(source);
            double sourceRadius = Math.Min(source.Width, source.Height) / 2;
            var delta = center - origin;
            var pen = Stroke(LoupeOutlineEnabled ? ringColor : Colors.White, LoupeOutlineEnabled ? LoupeOutlineWidth * .6 : 2);
            if (delta.Length > sourceRadius + radius)
            {
                var direction = Unit(delta);
                dc.DrawLine(pen, origin + direction * sourceRadius, center - direction * radius);
            }
            dc.DrawEllipse(null, pen, origin, sourceRadius, sourceRadius);
        }

        int shadowSize = (int)Math.Clamp(Math.Round(lens.Width), 1, 512);
        var shadows = GetLoupeShadows(shadowSize);
        Rect outerRect = lens.InsetBy(-28, -28).OffsetBy(0, 6);
        dc.DrawImage(shadows.Outer, outerRect);
        var clip = new EllipseGeometry(lens);
        dc.DrawEllipse(Brushes.White, null, center, radius, radius);
        dc.PushClip(clip);
        if (BakedBlurNSImage is { } baked)
            DrawNearestImage(dc, baked, lens);
        else
            DrawLoupeSample(dc, lens, LoupeSample(lens));
        dc.Pop();

        double ringRadius = Math.Max(0, radius - LoupeOutlineWidth / 2);
        var ring = LoupeOutlineEnabled ? (Brush)ringColor.ToBrush() : LoupeRing;
        var ringPen = new Pen(ring, Math.Min(LoupeOutlineWidth, radius));
        ringPen.Freeze();
        dc.DrawEllipse(null, ringPen, center, ringRadius, ringRadius);
        dc.PushClip(clip);
        dc.DrawImage(shadows.Inner, lens.InsetBy(-12, -12).OffsetBy(0, 3));
        dc.Pop();
    }

    private static void DrawNearestImage(DrawingContext dc, BitmapSource image, Rect rect)
    {
        var group = new DrawingGroup();
        RenderOptions.SetBitmapScalingMode(group, BitmapScalingMode.NearestNeighbor);
        group.Children.Add(new ImageDrawing(image, rect));
        if (group.CanFreeze)
            group.Freeze();
        dc.DrawDrawing(group);
    }

    private static (BitmapSource Outer, BitmapSource Inner) GetLoupeShadows(int size)
    {
        lock (LoupeShadows)
        {
            if (LoupeShadows.TryGetValue(size, out var shadows))
                return shadows;
            var outer = BitmapUtil.Render(new Size(size + 56, size + 56), 1, dc =>
                dc.DrawEllipse(Colors.Black.WithAlpha(.4).ToBrush(), null, new Point(size / 2d + 28, size / 2d + 28), size / 2d, size / 2d));
            var inner = BitmapUtil.Render(new Size(size + 24, size + 24), 1, dc =>
            {
                var edges = new RectangleGeometry(new Rect(0, 0, size + 24, size + 24));
                var hole = new EllipseGeometry(new Rect(12, 12, size, size));
                dc.DrawGeometry(Colors.Black.WithAlpha(.4).ToBrush(), null, new CombinedGeometry(GeometryCombineMode.Exclude, edges, hole));
            });
            shadows = (ModelGaussianBlur.Apply(outer, 14), ModelGaussianBlur.Apply(inner, 6));
            if (LoupeShadows.Count >= 16)
                LoupeShadows.Clear();
            LoupeShadows.Add(size, shadows);
            return shadows;
        }
    }

    private static LinearGradientBrush CreateLoupeRing()
    {
        var brush = new LinearGradientBrush(Colors.White.WithAlpha(.95), ColorExtensions.White(.7, .85), 90);
        brush.Freeze();
        return brush;
    }
}

