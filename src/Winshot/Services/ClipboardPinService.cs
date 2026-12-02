using System.Buffers.Binary;
using System.Runtime.InteropServices;
using System.Text;
using SkiaSharp;

namespace Winshot;

public abstract record ClipboardPinResult
{
    public sealed record Image(BitmapSource Value) : ClipboardPinResult;
    public sealed record Unsupported : ClipboardPinResult;
}

public static class ClipboardPinService
{
    private static readonly string[] ImageFormats =
        ["PNG", "TIFF", "JPEG", "JFIF", "HEIC", "HEIF", "GIF", "WebP", "AVIF"];

    public static ClipboardPinResult Image(IDataObject item)
    {
        BitmapSource? image = ImageFromItem(item) ?? TextImageFromItem(item);
        return image is not null ? new ClipboardPinResult.Image(image) : new ClipboardPinResult.Unsupported();
    }

    public static async Task<ClipboardPinResult> FromClipboard()
    {
        var dispatcher = Application.Current?.Dispatcher;
        if (dispatcher is not null && !dispatcher.CheckAccess())
            return await dispatcher.InvokeAsync(FromClipboard).Task.Unwrap();
        for (int attempt = 0; ; attempt++)
        {
            try { return Clipboard.GetDataObject() is { } item ? Image(item) : new ClipboardPinResult.Unsupported(); }
            catch (COMException) when (attempt < 5) { await Task.Delay(20 * (attempt + 1)); }
        }
    }

    private static BitmapSource? ImageFromItem(IDataObject item)
    {
        foreach (string format in ImageFormats)
        {
            if (GetBytes(item, format, SavedCaptureValidation.MaximumImageBytes) is not { } bytes) continue;
            if (format == "PNG")
            {
                if (HistoryImageSnapshot.DecodeBoundedPng(bytes) is { } png) return png;
                continue;
            }
            if (format == "WebP")
            {
                if (DecodeWebp(bytes) is { } webp) return webp;
                continue;
            }
            if (Decode(bytes) is { } bitmap) return bitmap;
        }
        if (GetBytes(item, ImageEncoder.DibV5ClipboardFormat, SavedCaptureValidation.MaximumImageBytes) is { } dib &&
            DecodeDibV5(dib) is { } native) return native;
        if (GetData(item, DataFormats.Bitmap) is BitmapSource source &&
            source.PixelWidth > 0 && source.PixelHeight > 0 &&
            (long)source.PixelWidth * source.PixelHeight <= SavedCaptureValidation.MaximumImagePixels)
            return new HistoryImageSnapshot.Image(source).Pixels;

        if (GetData(item, DataFormats.FileDrop) is string[] files && files.Length > 0)
            return FromFile(files[0]);
        foreach (var format in new[] { "UniformResourceLocatorW", "UniformResourceLocator" })
        {
            object? raw = GetData(item, format);
            string? text = raw as string;
            if (text is null && Bytes(raw, format, 64 * 1024) is { } uriBytes)
                text = (format.EndsWith('W') ? Encoding.Unicode : Encoding.ASCII).GetString(uriBytes).TrimEnd('\0');
            if (Uri.TryCreate(text, UriKind.Absolute, out var uri) && uri.IsFile && FromFile(uri.LocalPath) is { } file)
                return file;
        }
        return null;
    }

    private static BitmapSource? FromFile(string filePath)
    {
        try
        {
            if (!File.Exists(filePath)) return null;
            byte[] bytes = HistoryImageSnapshot.ReadBoundedFile(filePath);
            return Path.GetExtension(filePath).Equals(".webp", StringComparison.OrdinalIgnoreCase) ? DecodeWebp(bytes) : Decode(bytes);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException) { return null; }
    }

    private static BitmapSource? TextImageFromItem(IDataObject item)
    {
        if (GetBytes(item, DataFormats.Rtf, ClipboardHTML.MaximumInputBytes) is { } rtf &&
            ClipboardTextPinRenderer.AttributedStringFromRTF(rtf) is { } rich &&
            ClipboardTextPinRenderer.Render(rich) is { } rtfImage) return rtfImage;
        if (GetBytes(item, DataFormats.Html, ClipboardHTML.MaximumInputBytes) is { } html &&
            ClipboardTextPinRenderer.AttributedStringFromHTML(html) is { } document &&
            !ClipboardTextPinRenderer.ContainsAttachments(document) &&
            ClipboardTextPinRenderer.Render(document) is { } htmlImage) return htmlImage;
        var text = GetData(item, DataFormats.UnicodeText) as string ?? GetData(item, DataFormats.Text) as string;
        return text is not null ? ClipboardTextPinRenderer.Render(text) : null;
    }

    private static object? GetData(IDataObject item, string format)
    {
        try { return item.GetData(format, autoConvert: false); }
        catch (Exception ex) when (ex is COMException or NotSupportedException or ArgumentException or InvalidOperationException)
        {
            return null;
        }
    }

    private static byte[]? GetBytes(IDataObject item, string format, int maximum) => Bytes(GetData(item, format), format, maximum);

    private static byte[]? Bytes(object? data, string format, int maximum)
    {
        if (data is byte[] bytes) return bytes.Length <= maximum ? bytes : null;
        if (data is string text)
        {
            var encoding = format == DataFormats.Rtf ? Encoding.Latin1 : Encoding.UTF8;
            return encoding.GetByteCount(text) <= maximum ? encoding.GetBytes(text) : null;
        }
        if (data is Stream stream && stream.CanSeek && stream.Length <= maximum)
        {
            var buffer = new byte[(int)stream.Length];
            stream.Position = 0;
            try { stream.ReadExactly(buffer); return buffer; }
            catch (IOException) { }
        }
        return null;
    }

    private static BitmapSource? Decode(byte[] encoded)
    {
        try
        {
            using var stream = new MemoryStream(encoded, writable: false);
            var header = BitmapDecoder.Create(stream, BitmapCreateOptions.DelayCreation, BitmapCacheOption.None).Frames[0];
            if (header.PixelWidth <= 0 || header.PixelHeight <= 0 ||
                (long)header.PixelWidth * header.PixelHeight > SavedCaptureValidation.MaximumImagePixels) return null;
            return BitmapUtil.LoadFromBytes(encoded);
        }
        catch (Exception ex) when (ex is IOException or NotSupportedException or COMException or ArgumentException
            or InvalidOperationException) { return null; }
    }

    private static BitmapSource? DecodeWebp(byte[] bytes)
    {
        try
        {
            using var data = SKData.CreateCopy(bytes);
            using var codec = SKCodec.Create(data);
            if (codec is null || (long)codec.Info.Width * codec.Info.Height > SavedCaptureValidation.MaximumImagePixels) return null;
            using var bitmap = SKBitmap.Decode(codec, new SKImageInfo(codec.Info.Width, codec.Info.Height, SKColorType.Bgra8888, SKAlphaType.Premul));
            if (bitmap is null) return null;
            var pixels = new byte[checked(bitmap.RowBytes * bitmap.Height)];
            Marshal.Copy(bitmap.GetPixels(), pixels, 0, pixels.Length);
            return BitmapUtil.FromBgraPixels(pixels, bitmap.Width, bitmap.Height, premultiplied: true);
        }
        catch (Exception ex) when (ex is ArgumentException or InvalidOperationException or OverflowException) { return null; }
    }

    private static BitmapSource? DecodeDibV5(byte[] data)
    {
        int Get(int offset) => BinaryPrimitives.ReadInt32LittleEndian(data.AsSpan(offset));
        if (data.Length < 124 || Get(0) != 124 || Get(12) != (1 | 32 << 16) ||
            Get(16) is not (0 or 3) || (Get(16) == 3 &&
                (Get(40) != 0x00ff0000 || Get(44) != 0x0000ff00 || Get(48) != 0x000000ff))) return null;
        int width = Get(4), signedHeight = Get(8);
        if (width <= 0 || signedHeight == int.MinValue || signedHeight == 0) return null;
        int height = Math.Abs(signedHeight);
        if ((long)width * height > SavedCaptureValidation.MaximumImagePixels) return null;
        int stride = width * 4;
        if (data.Length - 124 < (long)stride * height) return null;
        int colorSpace = Get(56);
        int offset = 124;
        if (colorSpace is 0x4d424544 or 0x4c494e4b) // PROFILE_EMBEDDED / PROFILE_LINKED in packed DIBs
        {
            int profileOffset = Get(112), profileSize = Get(116);
            if (profileOffset < 124 || profileSize < 0 || (long)profileOffset + profileSize > data.Length) return null;
            offset = profileOffset + profileSize;
            if (data.Length - offset < (long)stride * height) return null;
        }
        var pixels = new byte[stride * height];
        for (int row = 0; row < height; row++)
            Buffer.BlockCopy(data, offset + (signedHeight < 0 ? row : height - row - 1) * stride, pixels, row * stride, stride);
        if (Get(52) != unchecked((int)0xff000000))
            for (int i = 3; i < pixels.Length; i += 4) pixels[i] = 255;
        double dpi = Get(24) > 0 ? Get(24) * .0254 : 96;
        return BitmapUtil.FromBgraPixels(pixels, width, height, dpi);
    }
}
