namespace Winshot;

internal static class ModelGaussianBlur
{
    // A three-pass box approximation of a Gaussian with edge extension.
    internal static BitmapSource Apply(BitmapSource bitmap, double sigma)
    {
        int width = bitmap.PixelWidth, height = bitmap.PixelHeight;
        var formatted = bitmap.Format == PixelFormats.Pbgra32 ? bitmap : new FormatConvertedBitmap(bitmap, PixelFormats.Pbgra32, null, 0);
        var source = new byte[width * height * 4];
        formatted.CopyPixels(source, width * 4, 0);
        var scratch = new byte[source.Length];

        const int passes = 3;
        int small = (int)Math.Floor(Math.Sqrt(12 * sigma * sigma / passes + 1));
        if (small % 2 == 0)
            small--;
        int large = small + 2;
        int smallPasses = (int)Math.Round((12 * sigma * sigma - passes * small * small - 4 * passes * small - 3 * passes) / (-4 * small - 4));
        for (int pass = 0; pass < passes; pass++)
        {
            int radius = ((pass < smallPasses ? small : large) - 1) / 2;
            if (radius < 1)
                continue;
            BlurAxis(source, scratch, height, width, width * 4, 4, radius);
            BlurAxis(scratch, source, width, height, 4, width * 4, radius);
        }
        var result = BitmapSource.Create(width, height, bitmap.DpiX, bitmap.DpiY, PixelFormats.Pbgra32, null, source, width * 4);
        result.Freeze();
        return result;
    }

    private static void BlurAxis(byte[] source, byte[] destination, int lines, int length, int lineStride, int pixelStride, int radius)
    {
        int diameter = radius * 2 + 1;
        Parallel.For(0, lines, line =>
        {
            int start = line * lineStride;
            for (int channel = 0; channel < 4; channel++)
            {
                int origin = start + channel;
                int sum = source[origin] * (radius + 1);
                for (int i = 1; i <= radius; i++)
                    sum += source[origin + Math.Min(i, length - 1) * pixelStride];
                for (int i = 0; i < length; i++)
                {
                    destination[origin + i * pixelStride] = (byte)((sum + radius) / diameter);
                    sum += source[origin + Math.Min(i + radius + 1, length - 1) * pixelStride]
                        - source[origin + Math.Max(0, i - radius) * pixelStride];
                }
            }
        });
    }
}
