using Vortice.MediaFoundation;
using static Vortice.MediaFoundation.MediaTypeAttributeKeys;

namespace Winshot;

/// <summary>
/// NV12 → BGRX for decoded video frames, with the matrix and range the stream declares (BT.601, BT.709,
/// SMPTE 240M or BT.2020; studio or full range), like Media Foundation's video processor. The Studio's software
/// decode path converts only the frames it keeps; Media Foundation's converter runs on every decoded frame.
/// </summary>
internal readonly struct StudioYuvConverter
{
    private const int One = 1 << 16;
    private readonly int lumaOffset, lumaScale, crToR, cbToG, crToG, cbToB; // 16.16 fixed point

    public StudioYuvConverter(uint matrix, bool fullRange)
    {
        var (kr, kb) = matrix switch
        {
            2 => (0.299, 0.114),      // BT.601
            3 => (0.212, 0.087),      // SMPTE 240M
            4 or 5 => (0.2627, 0.0593), // BT.2020
            _ => (0.2126, 0.0722),    // BT.709
        };
        double kg = 1 - kr - kb;
        double luma = fullRange ? 1 : 255d / 219, chroma = fullRange ? 1 : 255d / 224;
        lumaOffset = fullRange ? 0 : 16;
        lumaScale = Fixed(luma);
        crToR = Fixed(2 * (1 - kr) * chroma);
        cbToB = Fixed(2 * (1 - kb) * chroma);
        cbToG = Fixed(2 * kb * (1 - kb) / kg * chroma);
        crToG = Fixed(2 * kr * (1 - kr) / kg * chroma);
    }

    private static int Fixed(double value) => (int)Math.Round(value * One);

    /// <summary>The conversion a media type declares. Unknown matrices follow the video processor: BT.709 from 720 lines up.</summary>
    public static StudioYuvConverter For(IMFMediaType type, int height)
    {
        uint matrix = StudioMedia.GetUInt(type, YuvMatrix);
        if (matrix == 0) matrix = height >= 720 ? 1u : 2u;
        return new StudioYuvConverter(matrix, StudioMedia.GetUInt(type, VideoNominalRange) == 1);
    }

    /// <summary>Converts <paramref name="width"/>×<paramref name="height"/> pixels. <paramref name="luma"/> and
    /// <paramref name="chroma"/> point at the first visible luma sample and its interleaved CbCr pair (even offsets).</summary>
    public void Convert(IntPtr luma, IntPtr chroma, int pitch, int width, int height, IntPtr destination, int destinationStride)
    {
        var self = this;
        Parallel.For(0, (height + 1) / 2, pair =>
        {
            for (int row = pair * 2; row < Math.Min(height, pair * 2 + 2); row++)
                self.Row(luma + row * pitch, chroma + pair * pitch, width, destination + row * destinationStride);
        });
    }

    private unsafe void Row(IntPtr lumaRow, IntPtr chromaRow, int width, IntPtr destinationRow)
    {
        byte* y = (byte*)lumaRow, uv = (byte*)chromaRow, output = (byte*)destinationRow;
        for (int x = 0; x < width; x += 2)
        {
            int cb = uv[x] - 128, cr = uv[x + 1] - 128;
            int r = crToR * cr + One / 2, g = One / 2 - cbToG * cb - crToG * cr, b = cbToB * cb + One / 2;
            for (int i = x; i < Math.Min(width, x + 2); i++)
            {
                int c = (y[i] - lumaOffset) * lumaScale;
                byte* pixel = output + i * 4;
                pixel[0] = Clamp((c + b) >> 16);
                pixel[1] = Clamp((c + g) >> 16);
                pixel[2] = Clamp((c + r) >> 16);
                pixel[3] = 255;
            }
        }
    }

    private static byte Clamp(int value) => (byte)(value < 0 ? 0 : value > 255 ? 255 : value);
}
