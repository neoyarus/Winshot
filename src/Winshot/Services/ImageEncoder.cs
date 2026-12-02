using System.Buffers.Binary;
using System.Collections.ObjectModel;
using System.Runtime.InteropServices;
using SkiaSharp;
using Vortice.WIC;

namespace Winshot;

public static class ImageEncoder
{
    public enum Format { Png, Jpeg, Heic, Webp, Avif }

    public static Format ConfiguredFormat => Defaults.String("imageFormat") switch
    {
        "jpeg" => Format.Jpeg,
        "heic" => Format.Heic,
        "webp" => Format.Webp,
        "avif" => Format.Avif,
        _ => Format.Png
    };

    // Format and the enum have the same Swift name. C# requires a distinct property name.
    public static Format CurrentFormat => IsFormatAvailable(ConfiguredFormat) ? ConfiguredFormat : Format.Png;
    public static string FileExtension => CurrentFormat.FileExtension;
    public static bool DownscaleRetina => Defaults.Bool("downscaleRetina");
    public static bool ClipboardIncludesImageFormat => Defaults.Bool("clipboardIncludesImageFormat");
    public static double Quality
    {
        get
        {
            if (Defaults.Json("imageQuality") is not JsonValue setting) return .85;
            if (setting.TryGetValue<double>(out double quality)) return NormalizeQuality(quality);
            return setting.TryGetValue<int>(out int whole) ? NormalizeQuality(whole) : .85;
        }
    }
    public static IReadOnlyList<Format> AvailableFormats => Enum.GetValues<Format>().Where(IsFormatAvailable).ToArray();
    public const int WebPMaximumDimension = 16383;

    private static readonly Lazy<bool> HeicAvailable = new(() => Probe(Format.Heic));
    private static readonly Lazy<bool> AvifAvailable = new(() => Probe(Format.Avif));
    private static readonly Lazy<ColorContext> Srgb = new(() => new ColorContext(PixelFormats.Bgra32));
    public static bool IsFormatAvailable(Format format) => format switch
    {
        Format.Heic => HeicAvailable.Value,
        Format.Avif => AvifAvailable.Value,
        Format.Png or Format.Jpeg or Format.Webp => true,
        _ => false
    };

    private static bool Probe(Format format)
    {
        const int side = 256;
        byte[] probePixels = new byte[side * side * 4];
        probePixels.AsSpan().Fill(255);
        byte[]? data = EncodePixels(BitmapUtil.FromBgraPixels(probePixels, side, side), format, .85, false);
        if (data is null) return false;
        try
        {
            var decoded = BitmapUtil.LoadFromBytes(data);
            bool avifBrand = data.AsSpan(0, Math.Min(data.Length, 80)).IndexOf("avif"u8) >= 0;
            return (format == Format.Avif) == avifBrand && decoded.PixelWidth == side && decoded.PixelHeight == side;
        }
        catch (Exception ex) when (ex is NotSupportedException or FileFormatException or COMException)
        {
            return false;
        }
    }

    private static double NormalizeQuality(double quality) => double.IsFinite(quality) ? Math.Clamp(quality, .1, 1) : .85;

    public sealed class PreparedImage
    {
        public HistoryImageSnapshot.Image Image { get; }
        public Format Format { get; }
        public double Quality { get; }
        public bool DownscaleRetina { get; }
        public bool EmbedSrgbProfile { get; }

        public PreparedImage(BitmapSource source, Format? format = null, double? quality = null,
            bool? downscaleRetina = null, bool? embedSrgbProfile = null)
        {
            Image = new(source);
            Format = format ?? ConfiguredFormat;
            Quality = NormalizeQuality(quality ?? ImageEncoder.Quality);
            DownscaleRetina = downscaleRetina ?? ImageEncoder.DownscaleRetina;
            EmbedSrgbProfile = embedSrgbProfile ?? Defaults.Bool("embedSRGBProfile", true);
        }

        public BitmapSource PixelsForEncoding()
        {
            BitmapSource pixels = Image.Pixels;
            if (!DownscaleRetina || pixels.PixelWidth <= Image.PointSize.Width || pixels.PixelHeight <= Image.PointSize.Height)
                return pixels;
            return BitmapUtil.Resize(pixels, Math.Max(1, (int)Image.PointSize.Width),
                Math.Max(1, (int)Image.PointSize.Height), 96);
        }

        public byte[]? Encode() => Encode(PixelsForEncoding());
        public byte[]? Encode(BitmapSource pixels) => EncodePixels(pixels, Format, Quality, EmbedSrgbProfile);
    }

    public static byte[]? Encode(BitmapSource image)
    {
        return new PreparedImage(image, CurrentFormat).Encode();
    }

    public static BitmapSource ScaleImage(BitmapSource image, int pixelWidth, int pixelHeight) =>
        BitmapUtil.Resize(image, pixelWidth, pixelHeight);

    public static BitmapSource CompositeOverWhite(BitmapSource image)
    {
        if (image.Format == PixelFormats.Bgr24 || image.Format == PixelFormats.Bgr32) return image;
        byte[] pixels = BitmapUtil.GetBgraPixels(image, out _);
        for (int i = 0; i < pixels.Length; i += 4)
        {
            int alpha = pixels[i + 3];
            if (alpha == 255) continue;
            for (int c = 0; c < 3; c++)
                pixels[i + c] = (byte)((pixels[i + c] * alpha + 127) / 255 + (255 - alpha));
            pixels[i + 3] = 255;
        }
        return BitmapUtil.FromBgraPixels(pixels, image.PixelWidth, image.PixelHeight, image.DpiX);
    }

    public static void UnpremultiplyRGBA(Span<byte> pixels)
    {
        for (int i = 0; i + 3 < pixels.Length; i += 4)
        {
            int alpha = pixels[i + 3];
            if (alpha is 0 or 255) continue;
            for (int c = 0; c < 3; c++)
                pixels[i + c] = (byte)Math.Min(255, (pixels[i + c] * 255 + alpha / 2) / alpha);
        }
    }

    public static byte[]? EncodePixels(BitmapSource pixels, Format format, double quality = .85, bool embedSrgbProfile = true)
    {
        try
        {
            quality = NormalizeQuality(quality);
            switch (format)
            {
                case Format.Webp: return EncodeWebp(pixels, quality, embedSrgbProfile);
                case Format.Heic:
                case Format.Avif: return EncodeHeif(pixels, format, quality, embedSrgbProfile);
            }
            BitmapEncoder encoder = format == Format.Jpeg
                ? new JpegBitmapEncoder { QualityLevel = (int)Math.Round(100 * quality) }
                : new PngBitmapEncoder();
            if (format == Format.Jpeg) pixels = CompositeOverWhite(pixels);
            var contexts = embedSrgbProfile ? new ReadOnlyCollection<ColorContext>([Srgb.Value]) : null;
            encoder.Frames.Add(BitmapFrame.Create(pixels, null, null, contexts));
            using var output = new MemoryStream();
            encoder.Save(output);
            return output.ToArray();
        }
        catch (Exception ex) when (ex is ExternalException or NotSupportedException or InvalidOperationException
            or ArgumentException or IOException or OverflowException or SharpGen.Runtime.SharpGenException)
        {
            Log.Debug($"{format} encoding failed: {ex.Message}");
            return null;
        }
    }

    private static unsafe byte[]? EncodeWebp(BitmapSource pixels, double quality, bool embed)
    {
        if (pixels.PixelWidth > WebPMaximumDimension || pixels.PixelHeight > WebPMaximumDimension) return null;
        byte[] bgra = BitmapUtil.GetBgraPixels(pixels, out int stride);
        var info = new SKImageInfo(pixels.PixelWidth, pixels.PixelHeight, SKColorType.Bgra8888, SKAlphaType.Unpremul);
        fixed (byte* pointer = bgra)
        {
            using var pixmap = new SKPixmap(info, (IntPtr)pointer, stride);
            using var image = SKImage.FromPixels(pixmap);
            using var encoded = image.Encode(SKEncodedImageFormat.Webp, (int)Math.Round(quality * 100));
            if (encoded is null) return null;
            byte[] result = encoded.ToArray();
            if (!embed) return result;
            using var profile = Srgb.Value.OpenProfileStream();
            using var buffer = new MemoryStream();
            profile.CopyTo(buffer);
            bool alpha = false;
            for (int i = 3; i < bgra.Length && !alpha; i += 4) alpha = bgra[i] != 255;
            return AddWebpProfile(result, buffer.ToArray(), info.Width, info.Height, alpha);
        }
    }

    private static byte[] AddWebpProfile(byte[] webp, byte[] profile, int width, int height, bool alpha)
    {
        const int extendedHeaderEnd = 30;
        bool extended = webp.AsSpan(12, 4).SequenceEqual("VP8X"u8);
        using var stream = new MemoryStream();
        using var writer = new BinaryWriter(stream);
        writer.Write("RIFF"u8);
        writer.Write(webp.Length - 8 + 8 + profile.Length + (profile.Length & 1) + (extended ? 0 : 18));
        writer.Write("WEBP"u8);
        writer.Write("VP8X"u8);
        writer.Write(10);
        byte[] features = extended ? webp[20..extendedHeaderEnd] : new byte[10];
        features[0] |= (byte)(0x20 | (alpha ? 0x10 : 0));
        if (!extended)
        {
            for (int i = 0; i < 3; i++)
            {
                features[4 + i] = (byte)((width - 1) >> (8 * i));
                features[7 + i] = (byte)((height - 1) >> (8 * i));
            }
        }
        writer.Write(features);
        writer.Write("ICCP"u8);
        writer.Write(profile.Length);
        writer.Write(profile);
        if ((profile.Length & 1) != 0) writer.Write((byte)0);
        writer.Write(webp.AsSpan(extended ? extendedHeaderEnd : 12));
        return stream.ToArray();
    }

    private static unsafe byte[] EncodeHeif(BitmapSource pixels, Format format, double quality, bool embed)
    {
        using var factory = new IWICImagingFactory();
        using var encoder = factory.CreateEncoder(new Guid("e1e62521-6787-405b-a339-500715b5763f"));
        using var stream = new MemoryStream();
        encoder.Initialize(stream, BitmapEncoderCacheOption.NoCache);
        using var frame = encoder.CreateNewFrame(out var options);
        using (options)
        {
            ServicesNative.SetEncoderOption(options.NativePointer, "HeifCompressionMethod", 17,
                format == Format.Avif ? 3 : 2); // VT_UI1
            ServicesNative.SetEncoderOption(options.NativePointer, "ImageQuality", 4, BitConverter.SingleToInt32Bits((float)quality)); // VT_R4
            frame.Initialize(options);
        }
        frame.SetSize((uint)pixels.PixelWidth, (uint)pixels.PixelHeight);
        frame.SetResolution(pixels.DpiX, pixels.DpiY);
        if (embed)
        {
            using var context = factory.CreateColorContext();
            using var profile = Srgb.Value.OpenProfileStream();
            using var bytes = new MemoryStream();
            profile.CopyTo(bytes);
            byte[] profileBytes = bytes.ToArray();
            fixed (byte* ptr = profileBytes) context.InitializeFromMemory(ptr, (uint)profileBytes.Length);
            frame.SetColorContexts([context]);
        }
        byte[] data = BitmapUtil.GetBgraPixels(pixels, out int stride);
        fixed (byte* ptr = data)
        {
            using var bitmap = factory.CreateBitmapFromMemory((uint)pixels.PixelWidth, (uint)pixels.PixelHeight,
                Vortice.WIC.PixelFormat.Format32bppBGRA, (uint)stride, (uint)data.Length, ptr);
            frame.WriteSource(bitmap);
        }
        frame.Commit();
        encoder.Commit();
        return stream.ToArray();
    }

    public const string PngClipboardFormat = "PNG";
    public static string DibV5ClipboardFormat => DataFormats.GetDataFormat(17).Name;
    private static long clipboardGeneration;

    public static void CopyToClipboard(BitmapSource image) => _ = CopyToClipboardAsync(image);

    public static Task CopyToClipboardAsync(BitmapSource image)
    {
        var prepared = new PreparedImage(image);
        return CopyPreparedToClipboard(() => prepared);
    }

    internal static Task CopyFileToClipboard(string path) => CopyPreparedToClipboard(() =>
        BitmapUtil.TryLoad(path) is { } image ? new PreparedImage(image) : null);

    private static async Task CopyPreparedToClipboard(Func<PreparedImage?> prepare)
    {
        var dispatcher = Application.Current?.Dispatcher ?? Dispatcher.FromThread(Thread.CurrentThread);
        if (dispatcher is null) return;
        long generation = Interlocked.Increment(ref clipboardGeneration);
        uint sequence = ServicesNative.GetClipboardSequenceNumber();
        bool include = ClipboardIncludesImageFormat;
        try
        {
            var representations = await Task.Run(() =>
                prepare() is { } image ? ClipboardRepresentations(image, include) : []);
            if (representations.Count == 0) return;
            await dispatcher.InvokeAsync(async () =>
            {
                var data = CreateImageDataObject(representations);
                await SetClipboard(data, () => generation == Volatile.Read(ref clipboardGeneration) &&
                    sequence == ServicesNative.GetClipboardSequenceNumber());
            }).Task.Unwrap();
        }
        catch (Exception ex) { Log.Error("Screenshot clipboard copy failed", ex); }
    }

    public static List<(string Type, byte[] Data)> ClipboardRepresentations(PreparedImage prepared, bool includeConfiguredFormat)
    {
        BitmapSource pixels = prepared.PixelsForEncoding();
        var png = EncodePixels(pixels, Format.Png, embedSrgbProfile: prepared.EmbedSrgbProfile);
        if (png is null) return [];
        var representations = new List<(string, byte[])>();
        if (includeConfiguredFormat && prepared.Format != Format.Png && IsFormatAvailable(prepared.Format) &&
            prepared.Encode(pixels) is { } configured)
            representations.Add((prepared.Format.ClipboardFormat, configured));
        representations.Add((PngClipboardFormat, png));
        representations.Add((DibV5ClipboardFormat, EncodeDibV5(pixels)));
        return representations;
    }

    public static DataObject CreateImageDataObject(IEnumerable<(string Type, byte[] Data)> representations)
    {
        var data = new DataObject();
        foreach (var (type, bytes) in representations)
            data.SetData(type, new MemoryStream(bytes, writable: false), false);
        return data;
    }

    public static Task WriteImagePasteboard(IEnumerable<(string Type, byte[] Data)> representations) =>
        SetClipboard(CreateImageDataObject(representations));

    internal static async Task SetClipboard(DataObject data, Func<bool>? isCurrent = null)
    {
        Dispatcher? dispatcher = Application.Current?.Dispatcher;
        if (dispatcher is not null && !dispatcher.CheckAccess())
        {
            await dispatcher.InvokeAsync(() => SetClipboard(data, isCurrent)).Task.Unwrap();
            return;
        }
        for (int attempt = 0; isCurrent?.Invoke() != false; attempt++)
        {
            try { Clipboard.SetDataObject(data, copy: true); return; }
            catch (COMException) when (attempt < 5) { await Task.Delay(20 * (attempt + 1)); }
        }
    }

    private static byte[] EncodeDibV5(BitmapSource pixels)
    {
        const int headerSize = 124;
        byte[] data = new byte[checked(headerSize + pixels.PixelWidth * pixels.PixelHeight * 4)];
        void Write(int offset, int value) => BinaryPrimitives.WriteInt32LittleEndian(data.AsSpan(offset), value);
        Write(0, headerSize);
        Write(4, pixels.PixelWidth);
        Write(8, -pixels.PixelHeight);
        Write(12, 1 | (32 << 16));
        Write(16, 3); // BI_BITFIELDS
        Write(20, data.Length - headerSize);
        Write(24, (int)Math.Round(pixels.DpiX / .0254));
        Write(28, (int)Math.Round(pixels.DpiY / .0254));
        Write(40, 0x00ff0000);
        Write(44, 0x0000ff00);
        Write(48, 0x000000ff);
        Write(52, unchecked((int)0xff000000));
        Write(56, 0x73524742); // LCS_sRGB
        Write(108, 4); // LCS_GM_IMAGES
        var bgra = pixels.Format == PixelFormats.Bgra32 ? pixels : new FormatConvertedBitmap(pixels, PixelFormats.Bgra32, null, 0);
        bgra.CopyPixels(data, pixels.PixelWidth * 4, headerSize);
        return data;
    }
}

public static class ImageEncoderFormatExtensions
{
    extension(ImageEncoder.Format format)
    {
        public string FileExtension => format == ImageEncoder.Format.Jpeg ? "jpg" : format.ToString().ToLowerInvariant();
        public string DisplayName => format == ImageEncoder.Format.Webp ? "WebP" : format.ToString().ToUpperInvariant();
        public bool HasQuality => format != ImageEncoder.Format.Png;
        public string UtType => "image/" + format.ToString().ToLowerInvariant();
        public string ClipboardFormat => format == ImageEncoder.Format.Png ? ImageEncoder.PngClipboardFormat : format.DisplayName;
    }
}

internal static partial class ServicesNative
{
    [StructLayout(LayoutKind.Sequential)]
    private struct PropertyBagOption
    {
        public uint Type;
        public ushort VariantType;
        public ushort ClipboardFormat;
        public uint Hint;
        public IntPtr Name;
        public Guid ClassId;
    }

    [StructLayout(LayoutKind.Explicit, Size = 24)]
    private struct EncoderVariant
    {
        [FieldOffset(0)] public ushort Type;
        [FieldOffset(8)] public int Value;
    }

    internal static unsafe void SetEncoderOption(IntPtr propertyBag, string name, ushort type, int value)
    {
        if (propertyBag == IntPtr.Zero) throw new NotSupportedException("Encoder options are unavailable.");
        fixed (char* characters = name)
        {
            var option = new PropertyBagOption { Name = (IntPtr)characters, VariantType = type };
            var variant = new EncoderVariant { Type = type, Value = value };
            // IPropertyBag2::Write follows the three IUnknown methods and Read.
            var table = *(IntPtr**)propertyBag;
            var write = (delegate* unmanaged[Stdcall]<IntPtr, uint, PropertyBagOption*, EncoderVariant*, int>)table[4];
            Marshal.ThrowExceptionForHR(write(propertyBag, 1, &option, &variant));
        }
    }

    [LibraryImport("user32.dll")]
    internal static partial uint GetClipboardSequenceNumber();
}
