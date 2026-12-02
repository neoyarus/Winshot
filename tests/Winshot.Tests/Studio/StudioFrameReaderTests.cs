using System.Windows;
using System.Windows.Media.Imaging;
using Vortice.MediaFoundation;
using static Vortice.MediaFoundation.MediaFactory;
using static Vortice.MediaFoundation.MediaTypeAttributeKeys;

namespace Winshot.Tests.Studio;

public sealed class StudioFrameReaderTests
{
    private const int Fps = 15, Frames = 60, Width = 160, Height = 90; // 90 rows decode as 96: the display area is cropped

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void ReturnsTheFrameShowingAtEachTimeAcrossSeeksSkipsAndCacheHits(bool hardware)
    {
        using var folder = new VideoTimelineMediaTests.TestFolder();
        string path = folder.PathFor("numbered.mp4");
        WriteMovie(path, frame => Fill(frame, (_, _) => Gray(20 + frame * 3)));
        using var reader = new StudioFrameReader(path, hardware);
        // Forward steps, a jump past the seek distance, small steps back into frames that were decoded but
        // skipped, a seek back, and the last frame.
        int[] sequence = [0, 0, 1, 15, 15, 37, 36, 7, 19, 18, 3, 4, 30, 29, 28, 59, 59, 44];
        foreach (int expected in sequence)
        {
            var image = reader.Frame((expected + 0.5) / Fps);
            Assert.Equal(Width, image.PixelWidth);
            Assert.Equal(Height, image.PixelHeight);
            int luminance = Pixel(image, Width / 2, Height / 2)[1];
            Assert.True(Math.Abs((luminance - 20) / 3.0 - expected) < 0.7,
                $"Frame {expected} expected at {(expected + 0.5) / Fps:F3} s, got luminance {luminance}");
        }
    }

    [Fact]
    public void SoftwareConversionMatchesMediaFoundationsColorConverter()
    {
        using var folder = new VideoTimelineMediaTests.TestFolder();
        string path = folder.PathFor("colors.mp4");
        Color[] palette =
        [
            Color.FromRgb(230, 40, 40), Color.FromRgb(40, 200, 60), Color.FromRgb(40, 70, 230), Color.FromRgb(240, 220, 50),
            Color.FromRgb(20, 20, 20), Color.FromRgb(250, 250, 250), Color.FromRgb(200, 80, 200), Color.FromRgb(60, 200, 210),
            Color.FromRgb(128, 128, 128), Color.FromRgb(255, 140, 0), Color.FromRgb(90, 50, 20), Color.FromRgb(160, 200, 255),
        ];
        WriteMovie(path, _ => Fill(0, (x, y) => palette[y / 30 * 4 + x / 40]));
        using var reader = new StudioFrameReader(path, hardware: false);
        var converted = Pixels(reader.Frame(0.5 / Fps));
        var reference = MediaFoundationRgb(path);

        long total = 0;
        for (int i = 0; i < converted.Length; i += 4)
            for (int c = 0; c < 3; c++) total += Math.Abs(converted[i + c] - reference[i + c]);
        Assert.True(total / (Width * Height * 3.0) < 1.5, $"Mean difference {total / (Width * Height * 3.0):F2}");
        for (int block = 0; block < palette.Length; block++)
        {
            int x = block % 4 * 40 + 20, y = block / 4 * 30 + 15, i = (y * Width + x) * 4;
            for (int c = 0; c < 3; c++)
                Assert.InRange(converted[i + c], reference[i + c] - 2, reference[i + c] + 2);
        }
    }

    private static Color Gray(int value) => Color.FromRgb((byte)value, (byte)value, (byte)value);

    private static byte[] Fill(int frame, Func<int, int, Color> color)
    {
        var pixels = new byte[Width * Height * 4];
        for (int y = 0; y < Height; y++)
        for (int x = 0; x < Width; x++)
        {
            var c = color(x, y);
            int i = (y * Width + x) * 4;
            (pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]) = (c.B, c.G, c.R, 255);
        }
        return pixels;
    }

    private static void WriteMovie(string path, Func<int, byte[]> frame)
    {
        var plan = new VideoExportEncodingPlan(Width, Height, Fps, 2_000_000, VideoQuality.High, false);
        using var writer = new StudioMp4Writer(path, plan, 0, 1d / Fps);
        for (int n = 0; n < Frames; n++)
        {
            long start = StudioMedia.Ticks((double)n / Fps), end = StudioMedia.Ticks((n + 1d) / Fps);
            writer.WriteVideo(frame(n), start, end - start);
        }
        writer.Complete();
    }

    /// <summary>The first frame through Media Foundation's own YUV → RGB32 video processing.</summary>
    private static byte[] MediaFoundationRgb(string path)
    {
        StudioMedia.Startup();
        using var attributes = MFCreateAttributes(1);
        attributes.Set(SourceReaderAttributeKeys.EnableVideoProcessing, true);
        using var reader = MFCreateSourceReaderFromURL(path, attributes);
        reader.SetStreamSelection(SourceReaderIndex.AllStreams, false);
        reader.SetStreamSelection(SourceReaderIndex.FirstVideoStream, true);
        using (var type = MFCreateMediaType())
        {
            type.Set(MajorType, MediaTypeGuids.Video);
            type.Set(Subtype, VideoFormatGuids.Rgb32);
            reader.SetCurrentMediaType(SourceReaderIndex.FirstVideoStream, type);
        }
        while (true)
        {
            using var sample = reader.ReadSample(SourceReaderIndex.FirstVideoStream, SourceReaderControlFlag.None, out _, out var flags, out _);
            Assert.Equal(0, (int)(flags & SourceReaderFlag.EndOfStream));
            if (sample is null) continue;
            using var current = reader.GetCurrentMediaType(SourceReaderIndex.FirstVideoStream);
            int stride = unchecked((int)StudioMedia.GetUInt(current, DefaultStride));
            if (stride == 0) stride = -Width * 4;
            using var buffer = sample.ConvertToContiguousBuffer();
            buffer.Lock(out var data, out _, out _);
            try
            {
                var pixels = new byte[Width * Height * 4];
                for (int y = 0; y < Height; y++)
                {
                    int row = stride < 0 ? Height - 1 - y : y;
                    System.Runtime.InteropServices.Marshal.Copy(data + row * Math.Abs(stride), pixels, y * Width * 4, Width * 4);
                }
                return pixels;
            }
            finally { buffer.Unlock(); }
        }
    }

    private static byte[] Pixels(BitmapSource image)
    {
        var pixels = new byte[image.PixelWidth * image.PixelHeight * 4];
        image.CopyPixels(pixels, image.PixelWidth * 4, 0);
        return pixels;
    }

    private static byte[] Pixel(BitmapSource image, int x, int y)
    {
        var pixel = new byte[4];
        image.CopyPixels(new Int32Rect(x, y, 1, 1), pixel, 4, 0);
        return pixel;
    }
}
