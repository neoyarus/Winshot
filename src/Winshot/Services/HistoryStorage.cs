using System.Text.Json.Serialization;

namespace Winshot;

public sealed record HistoryRecord(
    string Id, string FileExtension, DateTimeOffset Timestamp, int PixelWidth, int PixelHeight,
    bool? HasAnnotations = null, DateTimeOffset? LastEditedAt = null, string? Revision = null)
{
    private static readonly HashSet<string> KnownExtensions = new(StringComparer.OrdinalIgnoreCase)
        { "png", "jpg", "jpeg", "heic", "webp", "gif", "tif", "tiff", "avif" };

    internal static HistoryRecord? Decode(JsonElement entry)
    {
        if (entry.ValueKind != JsonValueKind.Object) return null;
        string? id = String("id");
        string extension = String("fileExtension") ?? "png";
        string? revision = String("revision");
        if (!IsId(id) || !KnownExtensions.Contains(extension) ||
            (entry.TryGetProperty("revision", out var r) && r.ValueKind != JsonValueKind.Null && !IsId(revision))) return null;
        return new HistoryRecord(id!, extension, Date("timestamp") ?? DateTimeOffset.UnixEpoch,
            Integer("pixelWidth"), Integer("pixelHeight"),
            entry.TryGetProperty("hasAnnotations", out var a) && a.ValueKind is JsonValueKind.True or JsonValueKind.False ? a.GetBoolean() : null,
            Date("lastEditedAt"), revision);

        string? String(string name) => entry.TryGetProperty(name, out var val) && val.ValueKind == JsonValueKind.String
            ? val.GetString() : null;
        int Integer(string name) => entry.TryGetProperty(name, out var val) && val.ValueKind == JsonValueKind.Number &&
            val.TryGetInt32(out int number) ? Math.Max(0, number) : 0;
        DateTimeOffset? Date(string name)
        {
            if (!entry.TryGetProperty(name, out var val)) return null;
            if (val.ValueKind == JsonValueKind.String && val.TryGetDateTimeOffset(out var parsed)) return parsed;
            // Swift Codable dates in legacy history count seconds from 2001-01-01.
            if (val.ValueKind == JsonValueKind.Number && val.TryGetDouble(out double seconds) && double.IsFinite(seconds))
            {
                try { return DateTimeOffset.UnixEpoch.AddSeconds(978307200 + seconds); }
                catch (ArgumentOutOfRangeException) { }
            }
            return null;
        }
    }

    internal static bool IsId(string? id) => id?.Length == 36 && Guid.TryParseExact(id, "D", out _);

    public string Url(string directory, string suffix = "")
    {
        if (!IsId(Id) || (Revision is not null && !IsId(Revision)) || !KnownExtensions.Contains(FileExtension) ||
            (suffix.Length > 0 && (!suffix.StartsWith('_') || suffix[1..] is "" or "." or ".." ||
                suffix.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0)))
            throw new InvalidDataException("Invalid screenshot history path.");
        return Revision is not null
            ? Path.Combine(directory, Id, Revision, suffix.Length == 0 ? $"image.{FileExtension}" : suffix[1..])
            : Path.Combine(directory, suffix.Length == 0 ? $"{Id}.{FileExtension}" : Id + suffix);
    }
}

/// <summary>Serial owner of screenshot history index mutations.</summary>
public sealed class HistoryStorage
{
    public sealed record Commit(IReadOnlyList<HistoryRecord> Records, IReadOnlyList<string> ObsoleteFiles);

    public abstract record Operation
    {
        public sealed record Save(HistoryRecord Record, HistoryImageSnapshot Snapshot, int Maximum, bool OrderByEdit) : Operation;
        public sealed record Remove(IReadOnlySet<string> Ids) : Operation;
        public sealed record Prune(int Maximum, bool OrderByEdit) : Operation;
    }

    private static readonly JsonSerializerOptions IndexOptions = new(JsonOptions.Lenient) { PropertyNamingPolicy = JsonNamingPolicy.CamelCase };
    private readonly Action? beforeIndexPublication;
    private IReadOnlyList<HistoryRecord> records;
    private readonly object gate = new();
    private Task tail = Task.CompletedTask;
    public string Directory { get; }

    public HistoryStorage(string directory, IEnumerable<HistoryRecord> records, Action? beforeIndexPublication = null)
    {
        Directory = Path.GetFullPath(directory);
        this.records = records.ToArray();
        this.beforeIndexPublication = beforeIndexPublication;
    }

    public Task<Commit> Enqueue(Operation operation)
    {
        lock (gate)
        {
            var work = tail.ContinueWith(_ => Perform(operation), CancellationToken.None,
                TaskContinuationOptions.None, TaskScheduler.Default);
            tail = work;
            return work;
        }
    }

    public Task Cleanup(IEnumerable<string> files) => Task.Run(() =>
    {
        Exception? firstFailure = null;
        foreach (string file in files)
        {
            try
            {
                if (System.IO.Directory.Exists(file))
                {
                    System.IO.Directory.Delete(file, recursive: true);
                    string? parent = Path.GetDirectoryName(file);
                    if (parent is not null && HistoryRecord.IsId(Path.GetFileName(parent)) &&
                        !System.IO.Directory.EnumerateFileSystemEntries(parent).Any())
                        System.IO.Directory.Delete(parent);
                }
                else File.Delete(file);
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { firstFailure ??= ex; }
        }
        if (firstFailure is not null) throw firstFailure;
    });

    private Commit Perform(Operation operation)
    {
        var next = records.ToList();
        string? staged = null;
        try
        {
            switch (operation)
            {
                case Operation.Save(var record, var snapshot, var maximum, var orderByEdit):
                    if (record.Revision is null) throw new InvalidDataException("A saved revision must have an identifier.");
                    string folder = Path.GetDirectoryName(record.Url(Directory))!;
                    if (System.IO.Directory.Exists(folder)) throw new IOException("History revision already exists.");
                    System.IO.Directory.CreateDirectory(folder);
                    staged = folder;
                    snapshot.Composited.WritePNG(record.Url(Directory));
                    snapshot.Composited.WritePNG(record.Url(Directory, "_thumb.png"), 36);
                    snapshot.Composited.WritePNG(record.Url(Directory, "_preview.png"), 240);
                    snapshot.Raw?.WritePNG(record.Url(Directory, "_raw.png"));
                    if (snapshot.Annotations is { } annotations) AtomicFile.WriteAllBytes(record.Url(Directory, "_annotations.json"), annotations);
                    if (snapshot.EditState is { } edit) AtomicFile.WriteAllBytes(record.Url(Directory, "_edit.json"), edit);
                    next.RemoveAll(old => SameId(old.Id, record.Id));
                    next.Add(record);
                    next = Ordered(next, orderByEdit).Take(Math.Max(0, maximum)).ToList();
                    break;
                case Operation.Remove(var ids):
                    next.RemoveAll(record => ids.Contains(record.Id));
                    break;
                case Operation.Prune(var keep, var byEdit):
                    next = Ordered(next, byEdit).Take(Math.Max(0, keep)).ToList();
                    break;
            }

            // Compute all paths before publishing. Once committed, exceptions cannot remove the selected revision.
            var selected = next.Select(record => (Guid.Parse(record.Id), record.Revision)).ToHashSet();
            var obsolete = records.Where(old => !selected.Contains((Guid.Parse(old.Id), old.Revision)))
                .SelectMany(ObsoleteFiles).ToList();
            if (staged is not null && !next.Any(record => Path.GetDirectoryName(record.Url(Directory)) == staged))
                obsolete.Add(staged);

            using var transaction = new AtomicMediaSave(Path.Combine(Directory, "index.json"));
            File.WriteAllBytes(transaction.StagingURL, JsonSerializer.SerializeToUtf8Bytes(next, IndexOptions));
            transaction.Commit(beforePublish: beforeIndexPublication);
            staged = null;
            records = next.AsReadOnly();
            return new Commit(records, obsolete.AsReadOnly());
        }
        catch
        {
            if (staged is not null)
            {
                try { System.IO.Directory.Delete(staged, recursive: true); }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { Log.Warn(ex.Message); }
            }
            throw;
        }
    }

    private IEnumerable<string> ObsoleteFiles(HistoryRecord record) => record.Revision is not null
        ? [Path.GetDirectoryName(record.Url(Directory))!]
        : new[] { "", "_thumb.png", "_preview.png", "_raw.png", "_annotations.json", "_edit.json" }
            .Select(suffix => record.Url(Directory, suffix));

    internal static bool SameId(string left, string right) => string.Equals(left, right, StringComparison.OrdinalIgnoreCase);

    public static List<HistoryRecord> Ordered(IEnumerable<HistoryRecord> records, bool byEdit) =>
        records.OrderByDescending(record => byEdit ? record.LastEditedAt ?? record.Timestamp : record.Timestamp).ToList();
}
