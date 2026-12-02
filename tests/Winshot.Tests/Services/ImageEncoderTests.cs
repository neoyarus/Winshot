using System.Buffers.Binary;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
using SkiaSharp;
using ImageFormat = Winshot.ImageEncoder.Format;

namespace Winshot.Tests;

[Collection(ServicesDefaultsCollection.Name)]
public sealed class ImageEncoderTests
{
    [Fact]
    public async Task AvailableFormatsEncodeOnAWorkerAndRoundTrip()
    {
        using var defaults = new ServicesTestDefaults();
        Assert.Contains(ImageFormat.Png, ImageEncoder.AvailableFormats);
        Assert.Contains(ImageFormat.Jpeg, ImageEncoder.AvailableFormats);
        Assert.Contains(ImageFormat.Webp, ImageEncoder.AvailableFormats);
        var source = ServicesTestImage.Solid(Colors.DarkOrange, 256, 256);
        foreach (var format in ImageEncoder.AvailableFormats)
        {
            Assert.True(ImageEncoder.IsFormatAvailable(format));
            var prepared = new ImageEncoder.PreparedImage(source, format);
            var encoded = Assert.IsType<byte[]>(await Task.Run(prepared.Encode));
            if (format == ImageFormat.Webp)
            {
                using var bitmap = SKBitmap.Decode(encoded);
                Assert.NotNull(bitmap);
                Assert.Equal(256, bitmap.Width);
                Assert.Equal(256, bitmap.Height);
            }
            else
            {
                var bitmap = BitmapUtil.LoadFromBytes(encoded);
                Assert.Equal(256, bitmap.PixelWidth);
                Assert.Equal(256, bitmap.PixelHeight);
            }
        }
    }

    [Theory]
    [InlineData("png", ImageFormat.Png, "png", false)]
    [InlineData("jpeg", ImageFormat.Jpeg, "jpg", true)]
    [InlineData("webp", ImageFormat.Webp, "webp", true)]
    [InlineData("unknown", ImageFormat.Png, "png", false)]
    public void SettingsSelectCompatibleFormats(string key, ImageFormat format, string extension, bool quality)
    {
        using var defaults = new ServicesTestDefaults();
        Defaults.Set("imageFormat", key);
        Assert.Equal(format, ImageEncoder.CurrentFormat);
        Assert.Equal(extension, ImageEncoder.FileExtension);
        Assert.Equal(quality, format.HasQuality);
    }

    [Fact]
    public void QualityClampsAndPngPreservesPixels()
    {
        using var defaults = new ServicesTestDefaults();
        Defaults.Set("imageQuality", .01);
        Assert.Equal(.10, ImageEncoder.Quality);
        Defaults.Set("imageQuality", 5);
        Assert.Equal(1, ImageEncoder.Quality);
        Defaults.Remove("imageQuality");
        Assert.Equal(.85, ImageEncoder.Quality);

        var pixel = Color.FromArgb(128, 210, 85, 51);
        var image = ServicesTestImage.Solid(pixel, 1, 1);
        byte[] first = Assert.IsType<byte[]>(ImageEncoder.EncodePixels(image, ImageFormat.Png, .1));
        byte[] second = Assert.IsType<byte[]>(ImageEncoder.EncodePixels(image, ImageFormat.Png, 1));
        Assert.Equal(first, second);
        Assert.Equal(pixel, BitmapUtil.PixelAt(BitmapUtil.LoadFromBytes(first), 0, 0));
        Assert.True(first.AsSpan().IndexOf("iCCP"u8) >= 0);
        Assert.True(ImageEncoder.EncodePixels(image, ImageFormat.Png, embedSrgbProfile: false)!.AsSpan().IndexOf("iCCP"u8) < 0);
    }

    [Fact]
    public async Task PreparedPixelsAndSettingsAreSnapshottedAtRequestTime()
    {
        using var defaults = new ServicesTestDefaults();
        Defaults.Set("imageFormat", "png");
        Defaults.Set("imageQuality", .57);
        Defaults.Set("downscaleRetina", true);
        var source = new WriteableBitmap(4, 4, 192, 192, PixelFormats.Bgra32, null);
        var data = Enumerable.Range(0, 16).SelectMany(_ => new byte[] { 5, 15, 230, 255 }).ToArray();
        source.WritePixels(new Int32Rect(0, 0, 4, 4), data, 16, 0);
        var prepared = new ImageEncoder.PreparedImage(source);
        source.WritePixels(new Int32Rect(0, 0, 4, 4), new byte[64], 16, 0);
        Defaults.Set("imageFormat", "jpeg");
        Defaults.Set("imageQuality", .9);
        Defaults.Set("downscaleRetina", false);

        var result = BitmapUtil.LoadFromBytes(Assert.IsType<byte[]>(await Task.Run(prepared.Encode)));
        Assert.Equal(2, result.PixelWidth);
        Assert.Equal(2, result.PixelHeight);
        Assert.Equal(ImageFormat.Png, prepared.Format);
        Assert.Equal(.57, prepared.Quality);
        Assert.Equal(Color.FromRgb(230, 15, 5), BitmapUtil.PixelAt(result, 1, 1));
        Assert.Equal(4, new ImageEncoder.PreparedImage(prepared.Image.Pixels, downscaleRetina: false).PixelsForEncoding().PixelWidth);
        Assert.Equal(4, new ImageEncoder.PreparedImage(ServicesTestImage.Solid(Colors.Purple, 4, 4),
            downscaleRetina: true).PixelsForEncoding().PixelWidth);
    }

    [Fact]
    public void JpegUsesWhiteMatteAndQualityChangesFileSize()
    {
        var source = ServicesTestImage.Solid(Color.FromArgb(128, 20, 70, 160), 32, 32);
        var pixel = BitmapUtil.PixelAt(ImageEncoder.CompositeOverWhite(source), 10, 10);
        Assert.Equal(Color.FromArgb(255, 137, 162, 207), pixel);
        var jpeg = BitmapUtil.LoadFromBytes(ImageEncoder.EncodePixels(source, ImageFormat.Jpeg)!);
        Assert.InRange(BitmapUtil.PixelAt(jpeg, 10, 10).B, 202, 212);
        var data = new byte[128 * 128 * 4];
        new Random(51).NextBytes(data);
        var entropy = BitmapUtil.FromBgraPixels(data, 128, 128);
        Assert.True(ImageEncoder.EncodePixels(entropy, ImageFormat.Jpeg, .15)!.Length <
            ImageEncoder.EncodePixels(entropy, ImageFormat.Jpeg, 1)!.Length);
    }

    [Fact]
    public void WebpKeepsStraightAlphaAndRejectsOverLimitDimensions()
    {
        var image = ServicesTestImage.Solid(Color.FromArgb(128, 210, 70, 120));
        byte[] bytes = Assert.IsType<byte[]>(ImageEncoder.EncodePixels(image, ImageFormat.Webp, 1));
        Assert.True(bytes.AsSpan().IndexOf("ICCP"u8) >= 0);
        using var decoded = SKBitmap.Decode(bytes);
        var color = decoded.GetPixel(10, 10);
        Assert.InRange(color.Red, 200, 215);
        Assert.InRange(color.Alpha, 126, 130);
        var oversized = ServicesTestImage.Solid(Colors.White, ImageEncoder.WebPMaximumDimension + 1, 1);
        Assert.Null(ImageEncoder.EncodePixels(oversized, ImageFormat.Webp));

        byte[] premultiplied = [100, 64, 20, 128, 20, 70, 105, 255, 0, 0, 0, 0];
        ImageEncoder.UnpremultiplyRGBA(premultiplied);
        Assert.Equal(new byte[] { 199, 128, 40, 128, 20, 70, 105, 255, 0, 0, 0, 0 }, premultiplied);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void ClipboardOffersOnlyImagesAndKeepsTheNativeDibV5Alpha(bool optIn)
    {
        ServicesTestImage.OnSta(() =>
        {
            var image = ServicesTestImage.Solid(Color.FromArgb(117, 220, 98, 31));
            var prepared = new ImageEncoder.PreparedImage(image, ImageFormat.Jpeg, downscaleRetina: false);
            var representations = ImageEncoder.ClipboardRepresentations(prepared, optIn);
            string[] expected = optIn ? ["JPEG", "PNG", ImageEncoder.DibV5ClipboardFormat] : ["PNG", ImageEncoder.DibV5ClipboardFormat];
            Assert.Equal(expected, representations.Select(x => x.Type));
            byte[] dib = representations[^1].Data;
            Assert.Equal(124, BinaryPrimitives.ReadInt32LittleEndian(dib));
            Assert.Equal(-24, BinaryPrimitives.ReadInt32LittleEndian(dib.AsSpan(8)));
            Assert.Equal(new byte[] { 31, 98, 220, 117 }, dib[124..128]);

            var dataObject = ImageEncoder.CreateImageDataObject(representations);
            Assert.Equal(expected, dataObject.GetFormats(autoConvert: false));
            Assert.False(dataObject.GetDataPresent(DataFormats.FileDrop, autoConvert: false));
            if (dataObject is not System.Runtime.InteropServices.ComTypes.IDataObject native)
                throw new InvalidOperationException("DataObject has no OLE clipboard projection.");
            var format = new FORMATETC { cfFormat = 17, dwAspect = DVASPECT.DVASPECT_CONTENT, lindex = -1, tymed = TYMED.TYMED_HGLOBAL };
            Assert.Equal(0, native.QueryGetData(ref format));
            native.GetData(ref format, out var storage);
            IntPtr pointer = GlobalLock(storage.unionmember);
            try
            {
                Assert.NotEqual(IntPtr.Zero, pointer);
                Assert.Equal(124, Marshal.ReadInt32(pointer));
                Assert.Equal(117, Marshal.ReadByte(pointer, 127));
            }
            finally
            {
                if (pointer != IntPtr.Zero) GlobalUnlock(storage.unionmember);
                ReleaseStgMedium(ref storage);
            }
        });
    }

    [DllImport("ole32.dll")]
    private static extern void ReleaseStgMedium(ref STGMEDIUM medium);

    [DllImport("kernel32.dll")]
    private static extern IntPtr GlobalLock(IntPtr handle);

    [DllImport("kernel32.dll")]
    private static extern bool GlobalUnlock(IntPtr handle);
}
