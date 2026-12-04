namespace Winshot;

public sealed record HistoryEntry(string Id, string FileExtension, DateTimeOffset Timestamp, int PixelWidth, int PixelHeight,
    bool HasAnnotations = false, DateTimeOffset? LastEditedAt = null, BitmapSource? Thumbnail = null, string? Revision = null)
{
    public DateTimeOffset EffectiveSortDate => LastEditedAt ?? Timestamp;
    public string TimeAgoString
    {
        get
        {
            if (Timestamp.Year is < 1 or > 4000) return "-";
            double seconds = Math.Truncate((DateTimeOffset.Now - Timestamp).TotalSeconds);
            if (seconds < 5) return L("just now");
            if (seconds < 60) return LF("%ds ago", (int)seconds);
            if (seconds < 3600) return LF("%dm ago", (int)(seconds / 60));
            if (seconds < 86400) return LF("%dh ago", (int)(seconds / 3600));
            return Timestamp.ToLocalTime().ToString("MMM d, HH:mm");
        }
    }
}

public sealed class ScreenshotHistory
{
    public static ScreenshotHistory Shared => SharedInstance.Value;
    private static readonly Lazy<ScreenshotHistory> SharedInstance = new(() => new ScreenshotHistory());
    public const string DidChange = "macshot.screenshotHistoryDidChange";
    public static bool OrderByLastEdit => Defaults.Bool("historyOrderByLastEdit", true);
    public int MaxEntries => Defaults.Bool("historyUnlimited") ? int.MaxValue :
        Defaults.Json("historySize") is JsonValue setting && setting.TryGetValue<int>(out int size) ? Math.Max(0, size) : 10;
    private readonly string historyDir;
    private readonly HistoryStorage storage;
    private readonly Dispatcher? dispatcher;
    private readonly object gate = new();
    private readonly Dictionary<string, HistoryRecord> pendingRecords = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, Guid> hiddenIDs = new(StringComparer.OrdinalIgnoreCase);
    private readonly long maximumPendingBytes;
    private readonly int maximumPendingSaves;
    private IReadOnlyList<HistoryRecord> committedRecords;
    private IReadOnlyList<HistoryEntry> entries = [];
    private Task publicationTail = Task.CompletedTask;
    private int pendingSaves;
    private long pendingSnapshotBytes;
    public IReadOnlyList<HistoryEntry> Entries { get { lock (gate) return entries; } }
    public long PendingSnapshotBytes { get { lock (gate) return pendingSnapshotBytes; } }
    public bool HasPendingWrites { get { lock (gate) return !publicationTail.IsCompleted; } }

    public ScreenshotHistory(string? directory = null, long maximumPendingBytes = 512L * 1024 * 1024,
        int maximumPendingSaves = 32, Action? beforeIndexPublication = null)
    {
        dispatcher = Application.Current?.Dispatcher;
        this.maximumPendingBytes = Math.Max(1, maximumPendingBytes);
        this.maximumPendingSaves = Math.Max(1, maximumPendingSaves);
        historyDir = Path.GetFullPath(directory ?? AppPaths.HistoryDirectory);
        AppPaths.Ensure(historyDir);
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var (loaded, complete) = LoadIndex();
        committedRecords = loaded.Where(record => File.Exists(record.Url(historyDir)) && seen.Add(record.Id)).ToArray();
        storage = new HistoryStorage(historyDir, committedRecords, beforeIndexPublication);
        PublishEntries();
        var cutoff = DateTimeOffset.Now;
        if (complete) _ = Task.Run(() => HistoryFileCleanup.Sweep(historyDir, loaded.Select(record => record.Id), cutoff));
        if (committedRecords.Count > MaxEntries) PruneToMax();
    }

    private (List<HistoryRecord> Records, bool Complete) LoadIndex()
    {
        try
        {
            using var stream = File.OpenRead(Path.Combine(historyDir, "index.json"));
            using var json = JsonDocument.Parse(stream);
            if (json.RootElement.ValueKind != JsonValueKind.Array) return ([], false);
            var records = new List<HistoryRecord>();
            bool complete = true;
            foreach (var entry in json.RootElement.EnumerateArray())
            {
                if (HistoryRecord.Decode(entry) is { } record) records.Add(record);
                else complete = false;
            }
            return (records, complete);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException) { return ([], false); }
    }

    public bool ContainsEntry(string id)
    {
        lock (gate)
            return !hiddenIDs.ContainsKey(id) &&
                (pendingRecords.ContainsKey(id) || committedRecords.Any(record => HistoryStorage.SameId(record.Id, id)));
    }

    public string? Add(BitmapSource image, BitmapSource? rawImage = null, IReadOnlyList<Annotation>? annotations = null,
        CaptureEditState? editState = null, Action<bool>? completion = null)
    {
        int limit = MaxEntries;
        if (limit <= 0) { completion?.Invoke(false); return null; }
        string id = Guid.NewGuid().ToString();
        return Save(id, DateTimeOffset.Now, null, image, rawImage, annotations, editState, limit, completion) ? id : null;
    }

    public void UpdateEntry(string id, BitmapSource compositedImage, BitmapSource? rawImage,
        IReadOnlyList<Annotation>? annotations, CaptureEditState? editState = null, Action<bool>? completion = null)
    {
        int limit = MaxEntries;
        lock (gate)
        {
            var previous = pendingRecords.GetValueOrDefault(id) ?? committedRecords.FirstOrDefault(record => HistoryStorage.SameId(record.Id, id));
            if (limit <= 0 || hiddenIDs.ContainsKey(id) || previous is null) { completion?.Invoke(false); return; }
            Save(previous.Id, previous.Timestamp, DateTimeOffset.Now, compositedImage, rawImage, annotations, editState, limit, completion);
        }
    }

    private bool Save(string id, DateTimeOffset timestamp, DateTimeOffset? lastEdited, BitmapSource image,
        BitmapSource? rawImage, IReadOnlyList<Annotation>? annotations, CaptureEditState? editState, int limit, Action<bool>? completion)
    {
        try
        {
            lock (gate)
            {
                if (pendingSaves >= maximumPendingSaves || (pendingSaves > 0 && pendingSnapshotBytes >= maximumPendingBytes))
                    throw BusyError();
                var snapshot = new HistoryImageSnapshot(image, rawImage, annotations, editState);
                long bytes = snapshot.RetainedBytes;
                if (pendingSaves != 0 && bytes > maximumPendingBytes - pendingSnapshotBytes) throw BusyError();
                var record = new HistoryRecord(id, "png", timestamp, snapshot.Composited.Pixels.PixelWidth,
                    snapshot.Composited.Pixels.PixelHeight, snapshot.IsEditable ? true : null, lastEdited, Guid.NewGuid().ToString());
                pendingSaves++;
                pendingSnapshotBytes += bytes;
                pendingRecords[id] = record;
                Enqueue(new HistoryStorage.Operation.Save(record, snapshot, limit, OrderByLastEdit), success =>
                {
                    pendingSaves--;
                    pendingSnapshotBytes -= bytes;
                    if (pendingRecords.GetValueOrDefault(id)?.Revision == record.Revision) pendingRecords.Remove(id);
                }, completion);
            }
            return true;
        }
        catch (Exception ex)
        {
            Report(ex);
            completion?.Invoke(false);
            return false;
        }
    }

    private static IOException BusyError() => new(L("History is busy saving. Please try again shortly."));

    // Called with gate held. The chain includes publication and cleanup, so the next
    // mutation cannot invalidate paths while observers adopt the current records.
    private void Enqueue(HistoryStorage.Operation operation, Action<bool>? settle = null, Action<bool>? completion = null)
    {
        publicationTail = publicationTail.ContinueWith(async _ =>
        {
            HistoryStorage.Commit? commit = null;
            Exception? error = null;
            try { commit = await storage.Enqueue(operation); }
            catch (Exception ex) { error = ex; }

            void Adopt()
            {
                lock (gate)
                {
                    if (commit is not null) committedRecords = commit.Records;
                    settle?.Invoke(commit is not null);
                    PublishEntries();
                }
                if (error is not null) Report(error);
                try { completion?.Invoke(commit is not null); }
                catch (Exception ex) { Log.Error("History completion callback failed", ex); }
            }

            try
            {
                if (dispatcher is null) Adopt();
                else await dispatcher.InvokeAsync(Adopt);
            }
            finally
            {
                if (commit is not null)
                {
                    try { await storage.Cleanup(commit.ObsoleteFiles); }
                    catch (Exception ex) { Report(ex); }
                }
            }
        }, CancellationToken.None, TaskContinuationOptions.None, TaskScheduler.Default).Unwrap();
    }

    public async Task WaitUntilIdle()
    {
        Task tail;
        do
        {
            lock (gate) tail = publicationTail;
            try { await tail; }
            catch (Exception ex) { Log.Error("History publication callback failed", ex); }
            lock (gate) if (tail == publicationTail) return;
        }
        while (true);
    }

    private static void Report(Exception error)
    {
        Log.Error("Could not save the screenshot to history", error);
        ImageSaveService.ReportFailure(L("Could not save the screenshot to history.") + " " + error.Message);
    }

    private void PublishEntries()
    {
        entries = HistoryStorage.Ordered(committedRecords, OrderByLastEdit).Where(record => !hiddenIDs.ContainsKey(record.Id))
            .Select(record => new HistoryEntry(record.Id, record.FileExtension, record.Timestamp, record.PixelWidth,
                record.PixelHeight, record.HasAnnotations ?? false, record.LastEditedAt, Revision: record.Revision))
            .ToList().AsReadOnly();
        AppNotifications.Post(DidChange, this);
    }

    public void ApplyHistoryOrderPreference(bool persist = false)
    {
        lock (gate)
        {
            PublishEntries();
            if (persist) PruneToMax();
        }
    }

    public void PruneToMax()
    {
        lock (gate)
        {
            if (MaxEntries == 0) Clear();
            else Enqueue(new HistoryStorage.Operation.Prune(MaxEntries, OrderByLastEdit));
        }
    }

    public void RemoveEntry(string id)
    {
        lock (gate) Remove(new HashSet<string>(StringComparer.OrdinalIgnoreCase) { id });
    }

    public void Clear()
    {
        lock (gate) Remove(committedRecords.Select(record => record.Id).Concat(pendingRecords.Keys)
            .ToHashSet(StringComparer.OrdinalIgnoreCase));
    }

    private void Remove(HashSet<string> ids)
    {
        if (ids.Count == 0) return;
        var token = Guid.NewGuid();
        foreach (string id in ids)
        {
            hiddenIDs[id] = token;
            pendingRecords.Remove(id);
        }
        Enqueue(new HistoryStorage.Operation.Remove(ids), _ =>
        {
            foreach (string id in ids)
                if (hiddenIDs.GetValueOrDefault(id) == token) hiddenIDs.Remove(id);
        });
        PublishEntries();
    }

    private HistoryRecord Record(HistoryEntry entry)
    {
        lock (gate)
            return committedRecords.FirstOrDefault(record => HistoryStorage.SameId(record.Id, entry.Id)) ??
                new HistoryRecord(entry.Id, entry.FileExtension, entry.Timestamp, entry.PixelWidth, entry.PixelHeight,
                    entry.HasAnnotations, entry.LastEditedAt, entry.Revision);
    }

    public string FileURL(HistoryEntry entry) => Record(entry).Url(historyDir);
    public string SidecarURL(HistoryEntry entry, string suffix) => Record(entry).Url(historyDir, suffix);
    public BitmapSource? LoadImage(HistoryEntry entry) => BitmapUtil.TryLoad(FileURL(entry));
    public BitmapSource? LoadThumbnail(HistoryEntry entry) => BitmapUtil.TryLoad(SidecarURL(entry, "_thumb.png"));

    public void CopyEntry(int index)
    {
        var snapshot = Entries;
        if (index < 0 || index >= snapshot.Count) return;
        _ = ImageEncoder.CopyFileToClipboard(FileURL(snapshot[index]));
    }

    public IReadOnlyList<string> PreviewURLs(HistoryEntry entry)
    {
        var record = Record(entry);
        return [record.Url(historyDir, "_preview.png"), record.Url(historyDir)];
    }

    public BitmapSource? LoadPreview(HistoryEntry entry) => HistoryImageSnapshot.Preview(PreviewURLs(entry));

    public BitmapSource? LoadRawImage(HistoryEntry entry)
    {
        var record = Record(entry);
        return record.HasAnnotations == true
            ? Read(record, "_raw.png", HistoryImageSnapshot.DecodeBoundedPng)
            : null;
    }

    public List<Annotation>? LoadAnnotations(HistoryEntry entry)
    {
        var record = Record(entry);
        if (record.HasAnnotations != true) return null;
        return File.Exists(record.Url(historyDir, "_annotations.json"))
            ? Read(record, "_annotations.json", data => AnnotationSerializer.Decode(data))
            : [];
    }

    public CaptureEditState? LoadEditState(HistoryEntry entry)
    {
        var record = Record(entry);
        return record.HasAnnotations == true
            ? Read(record, "_edit.json", HistoryImageSnapshot.DecodeEditState)
            : null;
    }

    public sealed record EditableCapture(BitmapSource RawImage, List<Annotation> Annotations, CaptureEditState? EditState);

    public EditableCapture? LoadEditableCapture(HistoryEntry entry)
    {
        var record = Record(entry);
        if (record.HasAnnotations != true) return null;
        var raw = Read(record, "_raw.png", HistoryImageSnapshot.DecodeBoundedPng);
        if (raw is null) return null;
        const string annotationsSuffix = "_annotations.json", editSuffix = "_edit.json";
        bool hasAnnotations = Path.Exists(record.Url(historyDir, annotationsSuffix));
        bool hasEditState = Path.Exists(record.Url(historyDir, editSuffix));
        if (!hasAnnotations && !hasEditState) return null;
        var annotations = hasAnnotations ? Read(record, annotationsSuffix, data => AnnotationSerializer.Decode(data, requireAll: true)) : [];
        if (annotations is null) return null;
        var edit = hasEditState ? Read(record, editSuffix, HistoryImageSnapshot.DecodeEditState) : null;
        return hasEditState && edit is null ? null : new EditableCapture(raw, annotations, edit);
    }

    private T? Read<T>(HistoryRecord record, string suffix, Func<byte[], T?> decode) where T : class
    {
        try { return decode(HistoryImageSnapshot.ReadBoundedFile(record.Url(historyDir, suffix))); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException or NotSupportedException
            or ArgumentException or InvalidOperationException)
        {
            return null;
        }
    }
}
