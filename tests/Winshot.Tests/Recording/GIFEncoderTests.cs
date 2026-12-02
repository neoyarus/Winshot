using System.Windows.Media;
using System.Windows.Media.Imaging;
using Winshot;

namespace Winshot.Tests;

public sealed class GIFEncoderTests
{
    [Fact]
    public void VariablePresentationTimesAndFinalHoldDecode()
    {
        using var folder = new RecordingTestDirectory();
        string output = folder.FilePath("timed.gif");
        using var writer = new GIFEncoder(output);
        writer.AddFrame(Solid(5, 3, 20, 0, 0, 255), 5, 3, 20, 0);
        writer.AddFrame(Solid(5, 3, 20, 255, 0, 0), 5, 3, 20, .10);
        writer.AddFrame(Solid(5, 3, 20, 0, 255, 0), 5, 3, 20, .45);
        writer.Finish(1.25);
        Assert.Equal(new[] { 10, 35, 80 }, Delays(output));
        var frames = Decode(output);
        Assert.Equal(3, frames.Count);
        Assert.Equal(new byte[] { 0, 0, 255 }, ColorAt(frames[0], 0, 0));
        Assert.Equal(new byte[] { 255, 0, 0 }, ColorAt(frames[1], 0, 0));
        Assert.Equal(new byte[] { 0, 255, 0 }, ColorAt(frames[2], 0, 0));
    }

    [Fact]
    public void StaticHoldsCoalesceAndThenSplitAtTheGifDelayLimit()
    {
        using var folder = new RecordingTestDirectory();
        string output = folder.FilePath("hold.gif");
        using var writer = new GIFEncoder(output);
        var pixels = Solid(16, 8, 64, 100, 100, 100);
        for (int n = 0; n < 5; n++) writer.AddFrame(pixels, 16, 8, 64, n * 10);
        writer.Finish(8 * 3600);
        int[] delays = Delays(output);
        Assert.Equal(44, delays.Length);
        Assert.Equal(2_880_000, delays.Sum());
        Assert.All(delays, delay => Assert.InRange(delay, 1, 65535));
        Assert.True(new FileInfo(output).Length < 10000);
    }

    [Theory]
    [InlineData(12)]
    [InlineData(15)]
    [InlineData(24)]
    [InlineData(30)]
    public void FractionalFramePeriodsHaveNoCumulativeDrift(int fps)
    {
        using var folder = new RecordingTestDirectory();
        string output = folder.FilePath("rational.gif");
        using var writer = new GIFEncoder(output);
        var black = Solid(4, 4, 16, 0, 0, 0);
        var white = Solid(4, 4, 16, 255, 255, 255);
        for (int n = 0; n < fps * 4; n++) writer.AddFrame(n % 2 == 0 ? black : white, 4, 4, 16, n / (double)fps);
        writer.Finish(4);
        int[] delays = Delays(output);
        Assert.Equal(fps * 4, delays.Length);
        Assert.Equal(400, delays.Sum());
        Assert.All(delays, delay => Assert.True(delay > 0));
    }

    [Fact]
    public void OnePixelChangeWritesADeltaAndAllowsRecycledPaddedBuffers()
    {
        using var folder = new RecordingTestDirectory();
        string output = folder.FilePath("delta.gif");
        using var writer = new GIFEncoder(output);
        const int width = 37, height = 11, stride = 160;
        var frame = Solid(width, height, stride, 0, 255, 0);
        writer.AddFrame(frame, width, height, stride, 0);
        Array.Clear(frame, stride * 5 + 20, 4);
        frame[stride * 5 + 20] = 255;
        writer.AddFrame(frame, width, height, stride, .1);
        frame[stride * 5 + 20] = 0;
        frame[stride * 5 + 21] = 255;
        writer.AddFrame(frame, width, height, stride, .2);
        writer.Finish(.3);
        Assert.Equal(3, Decode(output).Count);
        Assert.True(new FileInfo(output).Length < 220);
    }

    [Fact]
    public void InvalidTimingAndWriteErrorsRemoveOnlyTheirOwnPartialOutputs()
    {
        using var folder = new RecordingTestDirectory();
        var pixels = Solid(4, 4, 16, 20, 200, 40);
        string valid = folder.FilePath("valid.gif");
        using (var writer = new GIFEncoder(valid))
        {
            writer.AddFrame(pixels, 4, 4, 16, 0);
            writer.Finish(.001);
            writer.Finish(double.NaN);
            Assert.Throws<InvalidOperationException>(() => writer.AddFrame(pixels, 4, 4, 16, 1));
        }
        Assert.Throws<IOException>(() => new GIFEncoder(valid));
        Assert.Equal(new[] { 1 }, Delays(valid));

        string bad = folder.FilePath("bad.gif");
        using (var writer = new GIFEncoder(bad))
        {
            writer.AddFrame(pixels, 4, 4, 16, 0);
            Assert.Throws<InvalidDataException>(() => writer.AddFrame(pixels, 4, 4, 16, .001));
            Assert.False(File.Exists(bad));
        }
        using (var writer = new GIFEncoder(bad, (_, _) => throw new IOException("write failed")))
            Assert.Throws<IOException>(() => writer.AddFrame(pixels, 4, 4, 16, 0));
        Assert.False(File.Exists(bad));
    }

    [Fact]
    public async Task CancelledExportPreservesExistingDestination()
    {
        using var folder = new RecordingTestDirectory();
        string output = folder.FilePath("existing.gif");
        File.WriteAllBytes(output, [7, 9, 12]);
        using var cancellation = new CancellationTokenSource();
        var request = new GIFExporter.Request(Frames, TimeSpan.FromSeconds(1), new(1, 5), output);
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() =>
            GIFExporter.Export(request, cancellation.Token, _ => cancellation.Cancel()));
        Assert.Equal(new byte[] { 7, 9, 12 }, File.ReadAllBytes(output));
        Assert.Single(Directory.GetFiles(folder.Root));

        static IEnumerable<RecordingVideoFrame> Frames(CancellationToken _)
        {
            var frame = BitmapSource.Create(4, 4, 96, 96, PixelFormats.Bgra32, null, new byte[64], 16);
            frame.Freeze();
            yield return new RecordingVideoFrame(frame, 0, TimeSpan.TicksPerSecond / 5);
            yield return new RecordingVideoFrame(frame, TimeSpan.TicksPerSecond / 5, TimeSpan.TicksPerSecond / 5);
        }
    }

    private static byte[] Solid(int width, int height, int stride, byte b, byte g, byte r)
    {
        var output = new byte[height * stride];
        for (int y = 0; y < height; y++)
            for (int x = 0; x < width; x++)
            {
                int offset = y * stride + x * 4;
                output[offset] = b;
                output[offset + 1] = g;
                output[offset + 2] = r;
                output[offset + 3] = 255;
            }
        return output;
    }

    private static IReadOnlyList<BitmapFrame> Decode(string path)
    {
        using var input = File.OpenRead(path);
        return new GifBitmapDecoder(input, BitmapCreateOptions.PreservePixelFormat, BitmapCacheOption.OnLoad).Frames;
    }

    private static int[] Delays(string path) =>
        Decode(path).Select(frame => (int)(ushort)((BitmapMetadata)frame.Metadata).GetQuery("/grctlext/Delay")).ToArray();

    private static byte[] ColorAt(BitmapSource image, int x, int y)
    {
        var bitmap = new FormatConvertedBitmap(image, PixelFormats.Bgr24, null, 0);
        var pixels = new byte[3];
        bitmap.CopyPixels(new System.Windows.Int32Rect(x, y, 1, 1), pixels, 3, 0);
        return pixels;
    }
}
