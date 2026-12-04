namespace Winshot;

public static class SettingsPortability
{
    public const string FileType = "macshot-settings";
    public const int SchemaVersion = 1;
    public const int MaxDataValueBytes = 2 * 1024 * 1024;
    private const string DataTag = "__macshotData__";
    private static readonly HashSet<string> ExcludedKeys =
    [
        "saveDirectory", "saveDirectoryBookmark", "recordingSaveDirectory", "recordingSaveDirectoryBookmark",
        "lastSelectionRect", "lastSelectionScreenFrame", "preSelectionResolutionPresetKind",
        "preSelectionResolutionPresetAspect", "preSelectionResolutionPresetWidth", "preSelectionResolutionPresetHeight",
        "selectedCameraDeviceUID", "selectedMicDeviceUID", "knownToolRawValues", "knownActionTags",
        "suppressMoveToApplications", "useWindowTitleInFilename", "relaunchHandoffPID", "relaunchHandoffDate",
        "gdriveUserEmail", "imgbbUploads",
        // Needs the helper this PC installed through UAC (Program Files and a scheduled task).
        ElevatedHelper.SettingKey,
    ];
    private static readonly string[] SystemPrefixes = ["NS", "Apple", "com.apple", "kCI", "_", "AK", "ACD", "KB_", "METAL_"];
    private static readonly HashSet<string> SystemExactKeys = ["Country", "NavPanelFileListModeForOpenMode", "shouldShowRSVPDataDetectors"];
    private static readonly string[] SecretSubstrings = ["apikey", "secret", "token", "password", "credential", "bookmark", "s3"];
    private static readonly HashSet<string> ForcedIncludeKeys = ["SUEnableAutomaticChecks"];
    // Defaults stores byte arrays as base64 strings. These keys hold binary values in the Windows settings store.
    private static readonly HashSet<string> DataKeys =
        ["beautifyCustomBgImageData", "videoTextLastUsedStyle", "videoEditorLook"];

    public static string SuggestedExportFilename() => $"winshot-settings-{DateTime.Now:yyyy-MM-dd}.json";
    public static void RevealSettingsFile() => Shell.RevealInExplorer(Defaults.FilePath);
    public static bool LooksSecret(string key) => SecretSubstrings.Any(part => key.Contains(part, StringComparison.OrdinalIgnoreCase));
    public static bool LooksAppAuthored(string key) => key.Length > 0 && char.IsLower(key[0]);
    public static bool IsPortable(string key) => !ExcludedKeys.Contains(key) && !LooksSecret(key) &&
        (ForcedIncludeKeys.Contains(key) || (!SystemExactKeys.Contains(key) &&
            !SystemPrefixes.Any(prefix => key.StartsWith(prefix, StringComparison.Ordinal)) && LooksAppAuthored(key)));
    public static IReadOnlyList<string> PortableKeysPresentInDefaults() => Defaults.AllKeys().Where(IsPortable).ToArray();

    public sealed record ExportResult(byte[] Data, IReadOnlyList<string> SkippedLargeKeys, int KeyCount);
    public sealed record ImportResult(int AppliedCount, IReadOnlyList<string> SkippedKeys, string? SourceAppVersion);
    public enum ErrorKind { NotJSON, WrongFileType, NewerSchema, MissingSettings }
    public sealed class ImportError(ErrorKind kind, int? found = null) : IOException(kind switch
    {
        ErrorKind.NewerSchema => L("This settings file was made by a newer version of macshot. Please update macshot first."),
        ErrorKind.MissingSettings => L("This settings file contains no settings."),
        _ => L("This file is not a valid macshot settings file.")
    })
    {
        public ErrorKind Kind { get; } = kind;
        public int? Found { get; } = found;
    }

    public static ExportResult ExportData()
    {
        var settings = new JsonObject();
        var skipped = new List<string>();
        foreach (var (key, value) in Defaults.Snapshot().OrderBy(pair => pair.Key, StringComparer.Ordinal))
        {
            if (!IsPortable(key) || value is null) continue;
            if (DataKeys.Contains(key) && value is JsonValue str && str.TryGetValue<string>(out var encoded) &&
                IsBase64(encoded, out int size))
            {
                if (size > MaxDataValueBytes) { skipped.Add(key); continue; }
                settings[key] = new JsonObject { [DataTag] = encoded };
            }
            else settings[key] = value.DeepClone();
        }

        var envelope = new JsonObject
        {
            ["type"] = FileType,
            ["schemaVersion"] = SchemaVersion,
            ["appVersion"] = AppInfo.Version,
            ["exportedAt"] = DateTimeOffset.UtcNow,
            ["settings"] = settings
        };
        return new ExportResult(JsonSerializer.SerializeToUtf8Bytes(envelope, JsonOptions.Indented), skipped, settings.Count);
    }

    public static Task<ExportResult> ExportToFile(string path) => Task.Run(() =>
    {
        var result = ExportData();
        AtomicFile.WriteAllBytes(path, result.Data);
        return result;
    });

    public static Task<ImportResult> ImportFromFile(string path) => Task.Run(() => ImportData(File.ReadAllBytes(path)));

    public static ImportResult ImportData(byte[] data)
    {
        JsonObject envelope;
        try { envelope = JsonNode.Parse(data) as JsonObject ?? throw new ImportError(ErrorKind.NotJSON); }
        catch (JsonException) { throw new ImportError(ErrorKind.NotJSON); }
        if (GetString(envelope["type"]) != FileType) throw new ImportError(ErrorKind.WrongFileType);
        if (envelope["schemaVersion"] is JsonValue value && value.TryGetValue<int>(out int schema) && schema > SchemaVersion)
            throw new ImportError(ErrorKind.NewerSchema, schema);
        if (envelope["settings"] is not JsonObject settings) throw new ImportError(ErrorKind.MissingSettings);

        var updated = Defaults.Snapshot();
        foreach (string key in updated.Select(pair => pair.Key).Where(IsPortable).ToArray()) updated.Remove(key);
        var skipped = new List<string>();
        int applied = 0;
        foreach (var (key, node) in settings)
        {
            if (!IsPortable(key)) { skipped.Add(key); continue; }
            updated[key] = Decode(node);
            applied++;
        }
        Defaults.ReplaceAll(updated);
        skipped.Sort(StringComparer.Ordinal);
        return new ImportResult(applied, skipped, GetString(envelope["appVersion"]));
    }

    private static JsonNode? Decode(JsonNode? node) => node switch
    {
        JsonObject obj when GetString(obj[DataTag]) is { } encoded && IsBase64(encoded, out _) => JsonValue.Create(encoded),
        JsonObject obj => new JsonObject(obj.Select(pair => KeyValuePair.Create(pair.Key, Decode(pair.Value)))),
        JsonArray arr => new JsonArray(arr.Select(Decode).ToArray()),
        _ => node?.DeepClone()
    };

    private static string? GetString(JsonNode? node) =>
        node is JsonValue value && value.TryGetValue<string>(out var result) ? result : null;

    private static bool IsBase64(string value, out int size)
    {
        if (!System.Buffers.Text.Base64.IsValid(value.AsSpan(), out size)) return false;
        return true;
    }
}
