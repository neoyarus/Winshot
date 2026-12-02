using System.IO.Compression;

namespace Winshot;

/// <summary>Standalone editable project with a raw PNG, edit sidecars, and a flattened fallback.</summary>
public static class MacshotProjectFile
{
    public const string FileExtension = "winshot";
    public const string TypeIdentifier = "com.sw33tlie.winshot.project";
    public const string FormatIdentifier = TypeIdentifier;
    public const int CurrentVersion = 1;
    public const int MaximumFileBytes = 1024 * 1024 * 1024;
    public static string ContentType => TypeIdentifier;
    private const string Manifest = "manifest.json";
    private const string ImageEntry = "image.png";
    private const string FlattenedEntry = "flattened.png";
    private const string AnnotationsEntry = "annotations.json";
    private const string EditStateEntry = "edit.json";
    private const int ManifestLimit = 1024 * 1024;

    public static bool IsProjectURL(string url) =>
        Path.GetExtension(url).Equals("." + FileExtension, StringComparison.OrdinalIgnoreCase);

    public sealed class Snapshot
    {
        public HistoryImageSnapshot.Image Raw { get; }
        public HistoryImageSnapshot.Image? Flattened { get; }
        public byte[]? AnnotationsJSON { get; }
        public byte[]? EditStateJSON { get; }
        public string AppVersion { get; }

        public Snapshot(BitmapSource rawImage, BitmapSource? flattenedImage, IReadOnlyList<Annotation> annotations,
            CaptureEditState? editState)
        {
            Raw = new(rawImage);
            if (flattenedImage is not null) Flattened = new(flattenedImage);
            if (annotations.Count > 0)
                AnnotationsJSON = AnnotationSerializer.Encode(annotations.ToList()) ?? throw new ProjectError(ErrorKind.CannotEncode);
            EditStateJSON = editState is null ? null : JsonSerializer.SerializeToUtf8Bytes(editState, HistoryImageSnapshot.SidecarOptions);
            AppVersion = AppInfo.Version;
        }

        public byte[] Encoded(DateTimeOffset? savedAt = null)
        {
            using var stream = new MemoryStream();
            EncodeTo(stream, savedAt);
            return stream.ToArray();
        }

        internal void EncodeTo(Stream destination, DateTimeOffset? savedAt = null)
        {
            if (!IsOpenable(Raw.Pixels)) throw new ProjectError(ErrorKind.ImageTooLarge);
            byte[] raw = Raw.PngData();
            if (raw.Length > SavedCaptureValidation.MaximumImageBytes) throw new ProjectError(ErrorKind.ImageTooLarge);
            if (AnnotationsJSON?.Length > SavedCaptureValidation.MaximumImageBytes ||
                EditStateJSON?.Length > SavedCaptureValidation.MaximumImageBytes) throw new ProjectError(ErrorKind.CannotEncode);
            byte[]? flattened = Flattened is not null && IsOpenable(Flattened.Pixels) ? Flattened.PngData() : null;
            var manifest = new JsonObject
            {
                ["format"] = FormatIdentifier,
                ["version"] = CurrentVersion,
                ["appVersion"] = AppVersion,
                ["savedAt"] = savedAt ?? DateTimeOffset.Now,
                ["imagePointWidth"] = Raw.PointSize.Width,
                ["imagePointHeight"] = Raw.PointSize.Height
            };
            using var archive = new ZipArchive(destination, ZipArchiveMode.Create, leaveOpen: true);
            WriteEntry(Manifest, JsonSerializer.SerializeToUtf8Bytes(manifest));
            WriteEntry(ImageEntry, raw);
            if (flattened is not null && flattened.Length <= SavedCaptureValidation.MaximumImageBytes)
                WriteEntry(FlattenedEntry, flattened);
            if (AnnotationsJSON is { } annotations) WriteEntry(AnnotationsEntry, annotations);
            if (EditStateJSON is { } edit) WriteEntry(EditStateEntry, edit);

            void WriteEntry(string name, byte[] bytes)
            {
                var entry = archive.CreateEntry(name, name.EndsWith(".png") ? CompressionLevel.NoCompression : CompressionLevel.Fastest);
                using var stream = entry.Open();
                stream.Write(bytes);
            }
        }
    }

    public sealed record DecodedArchive(BitmapSource Image, Size ImagePointSize, BitmapSource? Flattened,
        Size? FlattenedPointSize, byte[]? AnnotationsJSON, byte[]? EditStateJSON);

    public abstract record Contents
    {
        public sealed record Editable(BitmapSource RawImage, List<Annotation> Annotations, CaptureEditState? EditState) : Contents;
        public sealed record Flattened(BitmapSource Image) : Contents;
    }

    public enum ErrorKind { NotAProject, TooLarge, InvalidImage, CannotEncode, ImageTooLarge }
    public sealed class ProjectError(ErrorKind kind, Exception? inner = null) : IOException(kind switch
    {
        ErrorKind.TooLarge => L("The project file is too large to open."),
        ErrorKind.InvalidImage => L("The project's image could not be read."),
        ErrorKind.CannotEncode => L("The project could not be prepared for saving."),
        ErrorKind.ImageTooLarge => L("The image is too large to save as an editable project."),
        _ => L("The file is not a macshot project or is damaged.")
    }, inner)
    {
        public ErrorKind Kind { get; } = kind;
    }

    public static DecodedArchive Decode(string contentsOf)
    {
        using var stream = new FileStream(contentsOf, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
        return DecodeStream(stream);
    }

    public static Task<DecodedArchive> DecodeAsync(string contentsOf) => Task.Run(() => Decode(contentsOf));

    public static DecodedArchive Decode(byte[] data)
    {
        using var stream = new MemoryStream(data, writable: false);
        return DecodeStream(stream);
    }

    private static DecodedArchive DecodeStream(Stream stream)
    {
        if (stream.Length > MaximumFileBytes) throw new ProjectError(ErrorKind.TooLarge);
        try
        {
            using var archive = new ZipArchive(stream, ZipArchiveMode.Read, leaveOpen: true);
            if (archive.Entries.Count > 1024 || ReadEntry(Manifest, ManifestLimit) is not { } metadata)
                throw new ProjectError(ErrorKind.NotAProject);
            using var manifest = JsonDocument.Parse(metadata);
            var root = manifest.RootElement;
            if (root.ValueKind != JsonValueKind.Object || !root.TryGetProperty("format", out var format) ||
                format.ValueKind != JsonValueKind.String || format.GetString() != FormatIdentifier)
                throw new ProjectError(ErrorKind.NotAProject);
            byte[]? raw = ReadEntry(ImageEntry);
            if (raw is null) throw new ProjectError(ErrorKind.NotAProject);
            var image = HistoryImageSnapshot.DecodeBoundedPng(raw) ?? throw new ProjectError(ErrorKind.InvalidImage);
            var size = ValidPointSize(Number("imagePointWidth"), Number("imagePointHeight"), image);
            byte[]? flattenedPng = ReadOptional(FlattenedEntry);
            var flattened = flattenedPng is not null ? HistoryImageSnapshot.DecodeBoundedPng(flattenedPng) : null;
            double scale = image.PixelWidth / size.Width;
            Size? flatSize = flattened is not null ? new(flattened.PixelWidth / scale, flattened.PixelHeight / scale) : null;
            return new DecodedArchive(image, size, flattened, flatSize, ReadOptional(AnnotationsEntry), ReadOptional(EditStateEntry));

            double Number(string name) => root.TryGetProperty(name, out var number) && number.ValueKind == JsonValueKind.Number &&
                number.TryGetDouble(out double result) ? result : 0;

            byte[]? ReadOptional(string name)
            {
                // A present unreadable sidecar must cause flattened fallback during materialization.
                try { return ReadEntry(name); }
                catch (Exception ex) when (ex is InvalidDataException or IOException or NotSupportedException) { return []; }
            }

            byte[]? ReadEntry(string name, int limit = SavedCaptureValidation.MaximumImageBytes)
            {
                var entries = archive.Entries.Where(entry => entry.FullName == name).Take(2).ToList();
                if (entries.Count == 0) return null;
                if (entries.Count != 1 || entries[0].Length > limit) throw new InvalidDataException("Invalid project entry.");
                var entry = entries[0];
                byte[] bytes = new byte[(int)entry.Length];
                using var input = entry.Open();
                input.ReadExactly(bytes);
                if (input.ReadByte() != -1) throw new InvalidDataException("Invalid project entry length.");
                return bytes;
            }
        }
        catch (Exception ex) when (ex is InvalidDataException or JsonException or EndOfStreamException or NotSupportedException)
        {
            throw new ProjectError(ErrorKind.NotAProject, ex);
        }
    }

    private static Size ValidPointSize(double width, double height, BitmapSource image)
    {
        double sx = image.PixelWidth / width, sy = image.PixelHeight / height;
        return sx is >= .25 and <= 8 && sy is >= .25 and <= 8 && Math.Abs(sx - sy) < .05 * sx
            ? new Size(width, height)
            : new Size(image.PixelWidth, image.PixelHeight);
    }

    private static BitmapSource WithPointSize(BitmapSource image, Size points)
    {
        double x = 96 * image.PixelWidth / points.Width, y = 96 * image.PixelHeight / points.Height;
        if (Math.Abs(image.DpiX - x) < .0001 && Math.Abs(image.DpiY - y) < .0001) return image;
        var data = BitmapUtil.GetBgraPixels(image, out int stride);
        var bitmap = BitmapSource.Create(image.PixelWidth, image.PixelHeight, x, y, PixelFormats.Bgra32, null, data, stride);
        bitmap.Freeze();
        return bitmap;
    }

    public static Contents ContentsOf(DecodedArchive decoded)
    {
        try
        {
            var annotations = decoded.AnnotationsJSON is { } annotationData
                ? AnnotationSerializer.Decode(annotationData, requireAll: true) ?? throw new InvalidDataException()
                : [];
            var edit = decoded.EditStateJSON is { } editData
                ? HistoryImageSnapshot.DecodeEditState(editData) ?? throw new InvalidDataException()
                : null;
            return new Contents.Editable(WithPointSize(decoded.Image, decoded.ImagePointSize), annotations, edit);
        }
        catch (Exception ex) when (ex is JsonException or InvalidDataException or NotSupportedException or ArgumentException or InvalidOperationException)
        {
            if (decoded.Flattened is not { } fallback) throw new ProjectError(ErrorKind.NotAProject, ex);
            return new Contents.Flattened(decoded.FlattenedPointSize is { } size ? WithPointSize(fallback, size) : fallback);
        }
    }

    public static bool IsOpenable(BitmapSource image) =>
        (long)image.PixelWidth * image.PixelHeight <= SavedCaptureValidation.MaximumImagePixels;

    public static MediaExportCoordinator.Job Write(Snapshot snapshot, string url, Action<string?, Exception?>? completion = null)
    {
        return MediaExportCoordinator.Shared.Start(Path.GetFileName(url), L("Saving..."), (cancellation, _) =>
            MediaExportIO.Perform(() =>
            {
                cancellation.Check();
                using var transaction = new AtomicMediaSave(url);
                using (var stream = File.Create(transaction.StagingURL)) snapshot.EncodeTo(stream);
                transaction.Commit(beforePublish: cancellation.BeginPublication);
            }), error => completion?.Invoke(error is null ? url : null, error));
    }
}
