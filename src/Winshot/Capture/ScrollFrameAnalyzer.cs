namespace Winshot;

/// <summary>Pixel comparisons for the changing scrollbar and frozen header bands.</summary>
public static class ScrollFrameAnalyzer
{
    public const int DifferenceThreshold = 8;

    public static double? ValidatedVerticalShift(double shift, int frameHeight) =>
        frameHeight > 0 && double.IsFinite(shift) && Math.Abs(shift) < frameHeight ? shift : null;

    public sealed class Frame
    {
        internal Frame(byte[] bytes, int width, int height, int bytesPerRow)
        {
            Bytes = bytes;
            Width = width;
            Height = height;
            BytesPerRow = bytesPerRow;
        }

        public byte[] Bytes { get; }
        public int Width { get; }
        public int Height { get; }
        public int BytesPerRow { get; }
        public int RedOffset => 2;
        public int GreenOffset => 1;
        public int BlueOffset => 0;

        public int? Offset(int x, int y) =>
            (uint)x < Width && (uint)y < Height ? y * BytesPerRow + x * 4 : null;

        internal int? Luma(int x, int y) =>
            Offset(x, y) is int offset ? ScrollFrameAnalyzer.Luma(Bytes, offset) : null;
    }

    // WPF's CopyPixels exposes a caller-selected stride and converts supported layouts
    // to a common channel order. Keep the buffer overload for callers with padded rows.
    public static Frame? FrameFor(BitmapSource image)
    {
        if (image.Format != PixelFormats.Bgra32 && image.Format != PixelFormats.Pbgra32 &&
            image.Format != PixelFormats.Bgr32)
            return null;
        if ((long)image.PixelWidth * image.PixelHeight * 4 > Array.MaxLength)
            return null;
        var bytes = BitmapUtil.GetBgraPixels(image, out int stride);
        return FrameFor(bytes, image.PixelWidth, image.PixelHeight, stride);
    }

    public static Frame? FrameFor(byte[] bgra, int width, int height, int bytesPerRow) =>
        width > 0 && height > 0 && bytesPerRow >= (long)width * 4 &&
        (long)bytesPerRow * height <= bgra.Length ? new Frame(bgra, width, height, bytesPerRow) : null;

    internal static int Luma(byte[] bytes, int offset) =>
        (bytes[offset + 2] * 299 + bytes[offset + 1] * 587 + bytes[offset] * 114) / 1000;

    private static int PixelDifference(Frame a, Frame b, int x, int y)
    {
        int i = y * a.BytesPerRow + x * 4, j = y * b.BytesPerRow + x * 4;
        return Math.Abs(a.Bytes[i] - b.Bytes[j]) + Math.Abs(a.Bytes[i + 1] - b.Bytes[j + 1]) +
               Math.Abs(a.Bytes[i + 2] - b.Bytes[j + 2]);
    }

    public static int? ScrollbarWidth(BitmapSource current, BitmapSource previous) =>
        ScrollbarWidth(FrameFor(current), FrameFor(previous));

    public static int? ScrollbarWidth(Frame? current, Frame? previous)
    {
        if (current is not { } a || previous is not { } b || a.Width != b.Width || a.Height != b.Height)
            return null;
        int rowStart = a.Height * 2 / 10, rowEnd = a.Height * 8 / 10;
        if (rowEnd <= rowStart) return 0;
        int rowStep = Math.Max(1, (rowEnd - rowStart) / 40);
        int width = 0;
        for (int columnOffset = 0; columnOffset < Math.Min(50, a.Width / 8); columnOffset++)
        {
            int column = a.Width - 1 - columnOffset;
            int sad = 0, samples = 0;
            for (int row = rowStart; row < rowEnd; row += rowStep)
            {
                sad += PixelDifference(a, b, column, row);
                samples++;
            }
            if (sad / samples > DifferenceThreshold) width = columnOffset + 1;
            else if (width > 0) break;
        }
        return width;
    }

    public static int? FrozenTopRows(BitmapSource current, BitmapSource previous, int rightMarginPx) =>
        FrozenTopRows(FrameFor(current), FrameFor(previous), rightMarginPx);

    public static int? FrozenTopRows(Frame? current, Frame? previous, int rightMarginPx)
    {
        if (current is not { } a || previous is not { } b || a.Width != b.Width || a.Height != b.Height)
            return null;
        int lastColumn = Math.Max(1, a.Width - Math.Max(0, rightMarginPx));
        for (int row = 0; row < a.Height; row++)
        {
            long sad = 0;
            int samples = 0;
            for (int column = 0; column < lastColumn; column += 4)
            {
                sad += PixelDifference(a, b, column, row);
                samples++;
            }
            if (sad / samples > DifferenceThreshold) return row;
        }
        return a.Height;
    }
}
