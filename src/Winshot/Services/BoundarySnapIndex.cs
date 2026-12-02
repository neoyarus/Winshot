namespace Winshot;

public sealed class BoundarySnapIndex
{
    private const float MinimumMeanDifference = 28;
    private const float MinimumSupportFraction = .55f;
    private readonly float[] verticalDifferences;
    private readonly float[] horizontalDifferences;

    private BoundarySnapIndex(int width, int height, Rect drawRect)
    {
        Width = width;
        Height = height;
        DrawRect = drawRect;
        verticalDifferences = new float[width * height];
        horizontalDifferences = new float[width * height];
    }

    public int Width { get; }
    public int Height { get; }
    public Rect DrawRect { get; }
    public readonly record struct Hit(double ViewPosition, int PixelBoundary, float Strength);

    public static BoundarySnapIndex? Build(BitmapSource image, Rect drawRect)
    {
        int width = image.PixelWidth, height = image.PixelHeight;
        if (width < 2 || height < 2 || (long)width * height > 40_000_000 ||
            drawRect.IsZeroSize || !double.IsFinite(drawRect.Width) || !double.IsFinite(drawRect.Height))
            return null;

        var index = new BoundarySnapIndex(width, height, drawRect);
        var pixels = BitmapUtil.GetBgraPixels(image, out int stride);
        Parallel.For(0, height, y =>
        {
            int start = y * stride, row = y * width;
            for (int x = 1; x < width; x++)
                index.verticalDifferences[row + x] = ColorDistance(pixels, start + (x - 1) * 4, start + x * 4);
            if (y > 0)
            {
                for (int x = 0; x < width; x++)
                    index.horizontalDifferences[row + x] = ColorDistance(pixels, start - stride + x * 4, start + x * 4);
            }
        });
        return index;
    }

    public Hit? NearestVertical(double viewX, double yMinView, double yMaxView, double radiusPoints) =>
        Find(verticalDifferences, viewX, yMinView, yMaxView, radiusPoints, vertical: true);

    public Hit? NearestHorizontal(double viewY, double xMinView, double xMaxView, double radiusPoints) =>
        Find(horizontalDifferences, viewY, xMinView, xMaxView, radiusPoints, vertical: false);

    private Hit? Find(float[] differences, double axis, double min, double max, double radius, bool vertical)
    {
        if (!double.IsFinite(axis) || !double.IsFinite(min) || !double.IsFinite(max) || !double.IsFinite(radius))
            return null;
        int size = vertical ? Width : Height, spanSize = vertical ? Height : Width;
        double start = vertical ? DrawRect.Left : DrawRect.Top;
        double spanStart = vertical ? DrawRect.Top : DrawRect.Left;
        double scale = size / (vertical ? DrawRect.Width : DrawRect.Height);
        double spanScale = spanSize / (vertical ? DrawRect.Height : DrawRect.Width);
        int center = Pixel(axis, start, scale, size);
        int radiusPx = (int)Math.Clamp(Math.Round(radius * scale, MidpointRounding.AwayFromZero), 1, size);
        int lower = Pixel(Math.Min(min, max), spanStart, spanScale, spanSize);
        int upper = Math.Min(spanSize - 1, Pixel(Math.Max(min, max), spanStart, spanScale, spanSize));
        if (lower > upper)
            return null;

        int span = upper - lower + 1, bestDistance = int.MaxValue;
        Hit? best = null;
        for (int boundary = Math.Max(1, center - radiusPx); boundary <= Math.Min(size - 1, center + radiusPx); boundary++)
        {
            int distance = Math.Abs(boundary - center);
            if (distance >= bestDistance)
                continue;
            int offset = vertical ? lower * Width + boundary : boundary * Width + lower;
            int step = vertical ? Width : 1;
            float sum = 0;
            int support = 0;
            for (int i = 0; i < span; i++, offset += step)
            {
                float strength = differences[offset];
                sum += strength;
                if (strength >= MinimumMeanDifference)
                    support++;
            }

            float mean = sum / span;
            if (mean >= MinimumMeanDifference && (float)support / span >= MinimumSupportFraction)
            {
                best = new Hit(start + boundary / scale, boundary, mean);
                bestDistance = distance;
            }
        }
        return best;
    }

    private static int Pixel(double position, double start, double scale, int size) =>
        (int)Math.Clamp(Math.Round((position - start) * scale, MidpointRounding.AwayFromZero), 0, size);

    private static float ColorDistance(byte[] pixels, int a, int b)
    {
        int blue = pixels[a] - pixels[b];
        int green = pixels[a + 1] - pixels[b + 1];
        int red = pixels[a + 2] - pixels[b + 2];
        return MathF.Sqrt(blue * blue + green * green + red * red);
    }
}
