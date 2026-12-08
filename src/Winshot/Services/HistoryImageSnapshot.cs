using System.Buffers.Binary;
using System.Text.Json.Serialization;

namespace Winshot;

/// <summary>Immutable pixels and serialized edit sidecars for a history write.</summary>
public sealed class HistoryImageSnapshot
{
    internal static readonly JsonSerializerOptions SidecarOptions = new(JsonOptions.Lenient)
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
        IgnoreReadOnlyProperties = true
    };

    public sealed class Image
    {
        public BitmapSource Pixels { get; }
        public Size PointSize { get; }
        internal long RetainedBytes => checked(((long)Pixels.PixelWidth * Math.Max(32, Pixels.Format.BitsPerPixel) + 31) /
            32 * 4 * Pixels.PixelHeight);

        public Image(BitmapSource image)
        {
            PointSize = new Size(image.Width, image.Height);
            if (!double.IsFinite(PointSize.Width) || !double.IsFinite(PointSize.Height) ||
                PointSize.Width <= 0 || PointSize.Height <= 0 || image.PixelWidth <= 0 || image.PixelHeight <= 0)
                throw new ArgumentException("The capture has invalid dimensions.", nameof(image));

            // Captures are frozen by the foundation. Take an owning copy for any mutable source, and for a decoded
            // frame, whose decoder belongs to the thread that loaded it rather than the one that writes it.
            Pixels = BitmapUtil.Detached(image);
        }

        public static BitmapSource Render(BitmapSource source, int width, int height) => BitmapUtil.Resize(source, width, height);

        public byte[] PngData() => BitmapUtil.EncodePng(Pixels);

        public void WritePNG(string url, int? maximumPointDimension = null)
        {
            BitmapSource output = Pixels;
            if (maximumPointDimension is int max)
            {
                if (max <= 0) throw new ArgumentOutOfRangeException(nameof(maximumPointDimension));
                double factor = Math.Min(1, 2.0 * max / Math.Max(Pixels.PixelWidth, Pixels.PixelHeight));
                output = factor == 1
                    ? BitmapUtil.WithDpi(Pixels, 192)
                    : BitmapUtil.Resize(Pixels, Math.Max(1, (int)Math.Round(Pixels.PixelWidth * factor)),
                        Math.Max(1, (int)Math.Round(Pixels.PixelHeight * factor)), 192);
            }
            var encoder = new PngBitmapEncoder();
            encoder.Frames.Add(BitmapFrame.Create(output));
            using var file = new FileStream(url, FileMode.CreateNew, FileAccess.Write, FileShare.None);
            encoder.Save(file);
            file.Flush(flushToDisk: true);
        }
    }

    public Image Composited { get; }
    public Image? Raw { get; }
    public byte[]? Annotations { get; }
    public byte[]? EditState { get; }
    public bool IsEditable => Raw is not null && (Annotations is not null || EditState is not null);
    public long RetainedBytes => checked(Composited.RetainedBytes + (Raw?.RetainedBytes ?? 0) +
        (Annotations?.LongLength ?? 0) + (EditState?.LongLength ?? 0));

    public HistoryImageSnapshot(BitmapSource image, BitmapSource? rawImage, IReadOnlyList<Annotation>? annotations, CaptureEditState? editState)
    {
        Composited = new Image(image);
        bool needsAnnotations = annotations is { Count: > 0 };
        bool needsEditState = editState?.HasEditableState == true;
        if (needsAnnotations || needsEditState)
            Raw = new Image(rawImage ?? throw new ArgumentNullException(nameof(rawImage)));
        if (needsAnnotations)
            Annotations = AnnotationSerializer.Encode(annotations!.ToList()) ?? throw new InvalidDataException("Could not serialize annotations.");
        if (needsEditState) EditState = JsonSerializer.SerializeToUtf8Bytes(editState, SidecarOptions);
    }

    public static BitmapSource? Preview(IEnumerable<string> urls, int maximumPixels = 480)
    {
        if (maximumPixels <= 0) return null;
        foreach (string path in urls)
        {
            try
            {
                using var file = File.OpenRead(path);
                var preview = new BitmapImage();
                var metadata = BitmapDecoder.Create(file, BitmapCreateOptions.DelayCreation, BitmapCacheOption.None).Frames[0];
                int width = metadata.PixelWidth, height = metadata.PixelHeight;
                file.Position = 0;
                preview.BeginInit();
                preview.StreamSource = file;
                preview.CacheOption = BitmapCacheOption.OnLoad;
                if (Math.Max(width, height) > maximumPixels)
                {
                    if (width >= height) preview.DecodePixelWidth = maximumPixels;
                    else preview.DecodePixelHeight = maximumPixels;
                }
                preview.EndInit();
                preview.Freeze();
                return preview;
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or NotSupportedException
                or FileFormatException or System.Runtime.InteropServices.COMException or ArgumentException)
            {
                Log.Debug($"Could not load history preview: {path} ({ex.Message})");
            }
        }
        return null;
    }

    internal static BitmapSource? DecodeBoundedPng(byte[] data)
    {
        if (data.Length < 45 || data.Length > SavedCaptureValidation.MaximumImageBytes ||
            !data.AsSpan(0, 8).SequenceEqual(new byte[] { 137, 80, 78, 71, 13, 10, 26, 10 }) ||
            BinaryPrimitives.ReadUInt32BigEndian(data.AsSpan(8)) != 13 ||
            !data.AsSpan(12, 4).SequenceEqual("IHDR"u8)) return null;
        uint width = BinaryPrimitives.ReadUInt32BigEndian(data.AsSpan(16));
        uint height = BinaryPrimitives.ReadUInt32BigEndian(data.AsSpan(20));
        if (width == 0 || height == 0 || (ulong)width * height > SavedCaptureValidation.MaximumImagePixels) return null;
        bool imageData = false, complete = false;
        for (int offset = 8; offset <= data.Length - 12;)
        {
            uint length = BinaryPrimitives.ReadUInt32BigEndian(data.AsSpan(offset));
            if (length > data.Length - offset - 12) return null;
            var tag = data.AsSpan(offset + 4, 4);
            if (tag.SequenceEqual("acTL"u8)) return null;
            imageData |= tag.SequenceEqual("IDAT"u8);
            offset += (int)length + 12;
            if (!tag.SequenceEqual("IEND"u8)) continue;
            complete = length == 0 && offset == data.Length;
            break;
        }
        if (!imageData || !complete) return null;
        try
        {
            BitmapSource image = BitmapUtil.LoadFromBytes(data);
            return image.PixelWidth == width && image.PixelHeight == height ? image : null;
        }
        catch (Exception ex) when (ex is IOException or NotSupportedException or FileFormatException
            or System.Runtime.InteropServices.COMException or ArgumentException) { return null; }
    }

    internal static byte[] ReadBoundedFile(string path, long maximumBytes = SavedCaptureValidation.MaximumImageBytes)
    {
        using var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
        if (file.Length > maximumBytes) throw new InvalidDataException("The capture sidecar is too large.");
        byte[] result = new byte[checked((int)file.Length)];
        file.ReadExactly(result);
        return result;
    }

    internal static CaptureEditState? DecodeEditState(byte[] data)
    {
        using var document = JsonDocument.Parse(data);
        if (document.RootElement.ValueKind != JsonValueKind.Object) return null;
        var edit = document.RootElement.Deserialize<CaptureEditState>(SidecarOptions);
        if (edit?.CustomBeautifyBackgroundPNG is not null) return edit.CustomBeautifyBackground is not null ? edit : null;
        if (document.RootElement.EnumerateObject().Any(property =>
            property.Name.Equals("customBeautifyBackgroundPNG", StringComparison.OrdinalIgnoreCase) &&
            property.Value.ValueKind != JsonValueKind.Null)) return null;
        return edit;
    }
}
