using Frame = Winshot.ScrollFrameAnalyzer.Frame;

namespace Winshot.Tests;

public sealed class ScrollFrameAnalyzerTests
{
    private static readonly (int Red, int Green, int Blue, bool SkipAlpha)[] Layouts =
    [
        (2, 1, 0, false), // premultiplied first, little-endian (BGRA)
        (1, 2, 3, false), // premultiplied first, big-endian (ARGB)
        (3, 2, 1, false), // premultiplied last, little-endian (ABGR)
        (0, 1, 2, false), // premultiplied last, big-endian (RGBA)
        (1, 2, 3, true),
        (3, 2, 1, true),
        (1, 2, 3, false), // first, default byte order
        (0, 1, 2, false), // last, default byte order
    ];

    private static BitmapSource LayoutFrame(int layoutIndex, Func<int, int, byte[]> pixel, byte unused = 255)
    {
        const int width = 80, height = 40, stride = width * 4 + 16;
        var layout = Layouts[layoutIndex];
        var bytes = new byte[stride * height];
        Array.Fill(bytes, unused);
        for (int y = 0; y < height; y++)
            for (int x = 0; x < width; x++)
            {
                int offset = y * stride + x * 4;
                var color = pixel(x, y);
                bytes[offset + layout.Red] = color[0];
                bytes[offset + layout.Green] = color[1];
                bytes[offset + layout.Blue] = color[2];
            }

        // WPF stores these layouts in its canonical BGRA channel order. For
        // skip-alpha layouts use Bgr32, leaving the fourth byte untouched.
        var normalized = new byte[width * height * 4];
        for (int y = 0; y < height; y++)
            for (int x = 0; x < width; x++)
            {
                int source = y * stride + x * 4, target = (y * width + x) * 4;
                normalized[target] = bytes[source + layout.Blue];
                normalized[target + 1] = bytes[source + layout.Green];
                normalized[target + 2] = bytes[source + layout.Red];
                normalized[target + 3] = unused;
            }
        if (!layout.SkipAlpha)
            return BitmapUtil.FromBgraPixels(normalized, width, height, premultiplied: layoutIndex != 0);
        var bitmap = BitmapSource.Create(width, height, 96, 96, PixelFormats.Bgr32, null, normalized, width * 4);
        bitmap.Freeze();
        return bitmap;
    }

    [Fact]
    public void MatchingColoursCompareAcrossAllSupportedByteLayouts()
    {
        var reference = LayoutFrame(0, (_, _) => [40, 80, 120]);
        for (int layout = 0; layout < Layouts.Length; layout++)
        {
            var image = LayoutFrame(layout, (_, _) => [40, 80, 120]);
            var color = BitmapUtil.PixelAt(image, 0, 0);
            Assert.Equal(40, color.R);
            Assert.Equal(120, color.B);
            Assert.Equal(40, ScrollFrameAnalyzer.FrozenTopRows(image, reference, 0));
            Assert.Equal(0, ScrollFrameAnalyzer.ScrollbarWidth(image, reference));
        }
    }

    [Fact]
    public void EachColourChannelParticipatesInHeaderAndScrollbarDetection()
    {
        for (int layout = 0; layout < Layouts.Length; layout++)
        {
            var before = LayoutFrame(layout, (_, _) => [40, 80, 120]);
            for (int channel = 0; channel < 3; channel++)
            {
                byte[] Changed(bool change)
                {
                    byte[] rgb = [40, 80, 120];
                    if (change) rgb[channel] = 240;
                    return rgb;
                }
                var after = LayoutFrame(layout, (x, y) => Changed(y >= 12 || x >= 74));
                Assert.Equal(12, ScrollFrameAnalyzer.FrozenTopRows(after, before, 6));
                var scrollbar = LayoutFrame(layout, (x, _) => Changed(x >= 74));
                Assert.Equal(6, ScrollFrameAnalyzer.ScrollbarWidth(scrollbar, before));
            }
        }
    }

    [Fact]
    public void UnusedPixelByteDoesNotLookLikeScrolling()
    {
        for (int layout = 0; layout < Layouts.Length; layout++)
        {
            if (!Layouts[layout].SkipAlpha) continue;
            var before = LayoutFrame(layout, (_, _) => [40, 80, 120], unused: 0);
            var after = LayoutFrame(layout, (_, _) => [40, 80, 120], unused: 255);
            Assert.Equal(40, ScrollFrameAnalyzer.FrozenTopRows(after, before, 0));
            Assert.Equal(0, ScrollFrameAnalyzer.ScrollbarWidth(after, before));
        }
    }

    private static Frame MakeFrame(int width, int height, Func<int, int, (byte R, byte G, byte B)> pixel, int rowPadding = 0)
    {
        int stride = width * 4 + rowPadding;
        var bytes = new byte[stride * height];
        for (int y = 0; y < height; y++)
        {
            for (int x = 0; x < width; x++)
            {
                var (r, g, b) = pixel(x, y);
                int offset = y * stride + x * 4;
                bytes[offset] = b;
                bytes[offset + 1] = g;
                bytes[offset + 2] = r;
                bytes[offset + 3] = 255;
            }
            for (int pad = 0; pad < rowPadding; pad++)
                bytes[y * stride + width * 4 + pad] = (byte)((y * 31 + pad * 17) % 256);
        }
        return Assert.IsType<Frame>(rowPadding == 0
            ? ScrollFrameAnalyzer.FrameFor(BitmapUtil.FromBgraPixels(bytes, width, height))
            : ScrollFrameAnalyzer.FrameFor(bytes, width, height, stride));
    }

    private static Frame MakePage(int headerRows, int scrollOffset, int width = 80, int height = 60,
        int rowPadding = 0, int scrollbarWidth = 0) =>
        MakeFrame(width, height, (x, y) =>
        {
            if (scrollbarWidth > 0 && x >= width - scrollbarWidth)
            {
                int thumbTop = 10 + scrollOffset;
                return y >= thumbTop && y < thumbTop + 15 ? ((byte)40, (byte)40, (byte)40) : ((byte)230, (byte)230, (byte)230);
            }
            if (y < headerRows) return (10, 20, 30);
            int contentRow = y + scrollOffset;
            return ((byte)((contentRow * 37) % 256), (byte)((contentRow * 11) % 256), (byte)((x * 5) % 256));
        }, rowPadding);

    [Fact]
    public void RegistrationShiftNeedsFiniteOverlappingFrames()
    {
        foreach (double shift in new[] { double.NaN, double.PositiveInfinity, double.NegativeInfinity, 800, -800, 1e18 })
            Assert.Null(ScrollFrameAnalyzer.ValidatedVerticalShift(shift, 800));
        Assert.Null(ScrollFrameAnalyzer.ValidatedVerticalShift(10, 0));
        Assert.Equal(120.5, ScrollFrameAnalyzer.ValidatedVerticalShift(120.5, 800));
        Assert.Equal(-120.5, ScrollFrameAnalyzer.ValidatedVerticalShift(-120.5, 800));
        Assert.Equal(0, ScrollFrameAnalyzer.ValidatedVerticalShift(0, 800));
    }

    [Fact]
    public void FrameRejectsUnsupportedPixelFormats()
    {
        var gray = BitmapSource.Create(10, 10, 96, 96, PixelFormats.Gray8, null, new byte[100], 10);
        Assert.Null(ScrollFrameAnalyzer.FrameFor(gray));
    }

    [Fact]
    public void FrameAcceptsAPaddedThirtyTwoBitImage() =>
        Assert.Equal(80 * 4 + 28, MakePage(0, 0, rowPadding: 28).BytesPerRow);

    [Fact]
    public void OffsetsOutsideTheImageAreRefused()
    {
        var frame = MakePage(0, 0);
        Assert.Null(frame.Offset(-1, 0));
        Assert.Null(frame.Offset(0, -1));
        Assert.Null(frame.Offset(frame.Width, 0));
        Assert.Null(frame.Offset(0, frame.Height));
        Assert.NotNull(frame.Offset(frame.Width - 1, frame.Height - 1));
    }

    [Fact]
    public void HeaderIsFoundWhereTheContentStartsMoving() =>
        Assert.Equal(18, ScrollFrameAnalyzer.FrozenTopRows(MakePage(18, 12), MakePage(18, 0), 0));

    [Fact]
    public void HeaderDetectionIsUnaffectedByRowPadding() =>
        Assert.Equal(18, ScrollFrameAnalyzer.FrozenTopRows(MakePage(18, 12, rowPadding: 44), MakePage(18, 0, rowPadding: 44), 0));

    [Fact]
    public void APageWithoutAHeaderReportsZeroFrozenRows() =>
        Assert.Equal(0, ScrollFrameAnalyzer.FrozenTopRows(MakePage(0, 9), MakePage(0, 0), 0));

    [Fact]
    public void IdenticalFramesReportEveryRowFrozen()
    {
        var frame = MakePage(10, 0);
        Assert.Equal(60, ScrollFrameAnalyzer.FrozenTopRows(frame, frame, 0));
    }

    [Fact]
    public void TheScrollbarIsExcludedFromHeaderDetection() =>
        Assert.Equal(20, ScrollFrameAnalyzer.FrozenTopRows(MakePage(20, 14, scrollbarWidth: 6), MakePage(20, 0, scrollbarWidth: 6), 10));

    [Fact]
    public void MismatchedFrameSizesAreRefusedRatherThanGuessed()
    {
        var small = MakePage(5, 0, width: 40, height: 30);
        var large = MakePage(5, 5);
        Assert.Null(ScrollFrameAnalyzer.FrozenTopRows(large, small, 0));
        Assert.Null(ScrollFrameAnalyzer.ScrollbarWidth(large, small));
    }

    [Fact]
    public void AMarginWiderThanTheFrameStillComparesSomething() =>
        Assert.NotNull(ScrollFrameAnalyzer.FrozenTopRows(MakePage(15, 10), MakePage(15, 0), 9999));

    [Fact]
    public void ScrollbarWidthMatchesTheMovingStrip() =>
        Assert.InRange(Assert.IsType<int>(ScrollFrameAnalyzer.ScrollbarWidth(
            MakePage(0, 20, scrollbarWidth: 8), MakePage(0, 0, scrollbarWidth: 8))), 6, 10);

    [Fact]
    public void ScrollbarDetectionIsUnaffectedByRowPadding() =>
        Assert.InRange(Assert.IsType<int>(ScrollFrameAnalyzer.ScrollbarWidth(
            MakePage(0, 20, rowPadding: 12, scrollbarWidth: 8), MakePage(0, 0, rowPadding: 12, scrollbarWidth: 8))), 6, 10);

    [Fact]
    public void NoScrollbarMeansZeroWidth() =>
        Assert.Equal(0, ScrollFrameAnalyzer.ScrollbarWidth(
            MakeFrame(80, 60, (_, _) => (100, 100, 100)), MakeFrame(80, 60, (_, _) => (100, 100, 100))));

    [Fact]
    public void TinyFramesDoNotCrashTheScan()
    {
        foreach (int size in new[] { 1, 2, 3, 5 })
        {
            var before = MakeFrame(size, size, (x, _) => ((byte)(x * 10), 0, 0));
            var after = MakeFrame(size, size, (x, _) => ((byte)(x * 20), 0, 0));
            Assert.NotNull(ScrollFrameAnalyzer.ScrollbarWidth(after, before));
            Assert.NotNull(ScrollFrameAnalyzer.FrozenTopRows(after, before, 0));
        }
    }

    [Fact]
    public void OnePixelFrameIsHandled()
    {
        var a = MakeFrame(1, 1, (_, _) => (0, 0, 0));
        var b = MakeFrame(1, 1, (_, _) => (255, 255, 255));
        Assert.Equal(0, ScrollFrameAnalyzer.ScrollbarWidth(a, b));
        Assert.Equal(0, ScrollFrameAnalyzer.FrozenTopRows(a, b, 0));
    }

    [Fact]
    public void SubtleNoiseIsNotMistakenForContentChange()
    {
        var before = MakePage(25, 0);
        var after = MakeFrame(80, 60, (x, y) =>
        {
            if (y < 25) return (10, 21, 30);
            int row = y + 12;
            return ((byte)((row * 37) % 256), (byte)((row * 11) % 256), (byte)((x * 5) % 256));
        });
        Assert.Equal(25, ScrollFrameAnalyzer.FrozenTopRows(after, before, 0));
    }
}
