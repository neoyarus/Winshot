using PixelRange = Winshot.ScrollFrameMatcher.PixelRange;

namespace Winshot.Tests;

/// <summary>Paints the Swift fixtures in top-left physical pixels, independent of monitor DPI.</summary>
internal sealed class ScrollTestBitmap
{
    private readonly byte[] pixels;
    private Rect clip;

    internal ScrollTestBitmap(int width, int height)
    {
        Width = width;
        Height = height;
        pixels = new byte[width * height * 4];
        Array.Fill(pixels, (byte)255);
        clip = new Rect(0, 0, width, height);
    }

    internal int Width { get; }
    internal int Height { get; }

    internal void Clipped(Rect bounds, Action draw)
    {
        var previous = clip;
        clip = Rect.Intersect(clip, bounds);
        try { draw(); }
        finally { clip = previous; }
    }

    internal void Fill(int x, int y, int width, int height, double gray) =>
        Fill(new Rect(x, y, width, height), gray, gray, gray);

    internal void Fill(Rect rect, double gray) => Fill(rect, gray, gray, gray);

    internal void Fill(Rect rect, double red, double green, double blue, double alpha = 1)
    {
        var area = Rect.Intersect(clip, rect);
        if (area.IsEmpty) return;
        for (int y = (int)area.Top; y < area.Bottom; y++)
        {
            for (int x = (int)area.Left; x < area.Right; x++)
            {
                int offset = (y * Width + x) * 4;
                pixels[offset] = Blend(blue, pixels[offset]);
                pixels[offset + 1] = Blend(green, pixels[offset + 1]);
                pixels[offset + 2] = Blend(red, pixels[offset + 2]);
            }
        }
        byte Blend(double color, byte back) => (byte)Math.Round(color * 255 * alpha + back * (1 - alpha),
            MidpointRounding.AwayFromZero);
    }

    internal BitmapSource MakeImage() => BitmapUtil.FromBgraPixels(pixels, Width, Height);

    internal static int Next(ref ulong seed)
    {
        seed = unchecked(seed * 6364136223846793005UL + 1442695040888963407UL);
        return (int)(seed >> 33);
    }

    internal void Video(int top, int height, PixelRange columns, int moment)
    {
        ulong seed = unchecked((ulong)moment * 2862933555777941757UL + 3037000493UL);
        for (int y = 0; y < height; y += 8)
            for (int x = columns.LowerBound; x < columns.UpperBound; x += 8)
            {
                Next(ref seed);
                Fill(x, top + y, 8, 8, (seed >> 56) / 255.0);
            }
    }
}
