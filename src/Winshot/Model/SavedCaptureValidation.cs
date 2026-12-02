using System.Buffers.Binary;

namespace Winshot;

public static class SavedCaptureValidation
{
    public const int MaximumImagePixels = 128 * 1024 * 1024;
    public const int MaximumImageBytes = 128 * 1024 * 1024;
    public const int MaximumRTFBytes = 4 * 1024 * 1024;
    public const double MaximumCoordinate = 1_000_000;

    public static T Bounded<T>(T value, T min, T max, T fallback)
        where T : System.Numerics.IFloatingPointIeee754<T> =>
        T.IsFinite(value) ? T.Clamp(value, min, max) : fallback;

    public static BitmapSource? Image(byte[] data, int maximumPixels = MaximumImagePixels)
    {
        if (data.Length is < 45 or > MaximumImageBytes ||
            !data.AsSpan(0, 8).SequenceEqual(new byte[] { 137, 80, 78, 71, 13, 10, 26, 10 }) ||
            BinaryPrimitives.ReadUInt32BigEndian(data.AsSpan(8)) != 13 ||
            !data.AsSpan(12, 4).SequenceEqual("IHDR"u8))
            return null;

        uint width = BinaryPrimitives.ReadUInt32BigEndian(data.AsSpan(16));
        uint height = BinaryPrimitives.ReadUInt32BigEndian(data.AsSpan(20));
        if (width == 0 || height == 0 || maximumPixels < 1 || (ulong)width * height > (ulong)maximumPixels)
            return null;

        bool hasImageData = false, complete = false;
        for (int offset = 8; offset <= data.Length - 12;)
        {
            uint length = BinaryPrimitives.ReadUInt32BigEndian(data.AsSpan(offset));
            if (length > data.Length - offset - 12)
                return null;
            var type = data.AsSpan(offset + 4, 4);
            if (type.SequenceEqual("acTL"u8))
                return null;
            hasImageData |= type.SequenceEqual("IDAT"u8);
            offset += (int)length + 12;
            if (type.SequenceEqual("IEND"u8))
            {
                complete = length == 0 && offset == data.Length;
                break;
            }
        }

        if (!hasImageData || !complete)
            return null;

        try
        {
            var image = BitmapUtil.LoadFromBytes(data);
            return image.PixelWidth == width && image.PixelHeight == height ? image : null;
        }
        catch (Exception e) when (e is IOException or ArgumentException or InvalidOperationException or
                                    NotSupportedException or System.Runtime.InteropServices.COMException)
        {
            return null;
        }
    }

    public static Point? Point(double[]? values) =>
        values is { Length: 2 } && values.All(ValidCoordinate) ? new Point(values[0], values[1]) : null;

    public static Rect? Rect(double[]? values) =>
        values is { Length: 4 } && values.All(ValidCoordinate) && values[2] >= 0 && values[3] >= 0
            ? new Rect(values[0], values[1], values[2], values[3])
            : null;

    public static bool CanRenderText(Size size) =>
        double.IsFinite(size.Width) && double.IsFinite(size.Height) && size.Width > 0 && size.Height > 0
        && Math.Ceiling(size.Width * 2) * Math.Ceiling(size.Height * 2) <= MaximumImagePixels;

    private static bool ValidCoordinate(double value) => Math.Abs(value) <= MaximumCoordinate;
}
