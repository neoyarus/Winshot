using System.Globalization;

namespace Winshot;

/// <summary>
/// Windows equivalent of <c>UserDefaults.standard</c>. Same keys as macshot, same
/// "missing value" semantics (bool → false, integer → 0, double → 0, string → null).
/// Stored as JSON in <c>%APPDATA%\Winshot\settings.json</c>; writes are debounced and atomic.
/// Thread-safe.
/// </summary>
public static class Defaults
{
    private static readonly object Lock = new();
    private static JsonObject _store = new();
    private static string _path = Path.Combine(AppPaths.RoamingDataDirectory, "settings.json");
    private static Timer? _saveTimer;
    private static bool _dirty;

    /// <summary>Raised (on the calling thread) after a key is set or removed. Argument: key.</summary>
    public static event Action<string>? Changed;

    /// <summary>Posted through <see cref="AppNotifications"/> after any change (UserDefaults.didChangeNotification).</summary>
    public const string DidChangeNotification = "UserDefaultsDidChange";

    static Defaults() => Load();

    public static string FilePath => _path;

    /// <summary>Points the store at another file (tests, settings import). Reloads immediately.</summary>
    public static void UseStore(string path)
    {
        lock (Lock)
        {
            _path = path;
            Load();
        }
    }

    private static void Load()
    {
        lock (Lock)
        {
            try
            {
                if (File.Exists(_path))
                {
                    var node = JsonNode.Parse(File.ReadAllText(_path));
                    _store = node as JsonObject ?? new JsonObject();
                    return;
                }
            }
            catch (Exception ex)
            {
                Log.Error("Defaults: failed to read settings, starting fresh", ex);
                try { File.Copy(_path, _path + ".corrupt", overwrite: true); } catch { }
            }
            _store = new JsonObject();
        }
    }

    // MARK: - Reads

    public static bool Has(string key) { lock (Lock) return _store.ContainsKey(key) && _store[key] != null; }

    /// <summary>UserDefaults.object(forKey:) — the raw value or null.</summary>
    public static object? Object(string key)
    {
        lock (Lock)
        {
            if (!_store.TryGetPropertyValue(key, out var n) || n == null) return null;
            return ToClr(n);
        }
    }

    public static bool Bool(string key)
    {
        lock (Lock)
        {
            if (!_store.TryGetPropertyValue(key, out var n) || n is not JsonValue v) return false;
            if (v.TryGetValue<bool>(out var b)) return b;
            if (TryNumber(v, out var d)) return d != 0;
            if (v.TryGetValue<string>(out var s))
                return s.Equals("true", StringComparison.OrdinalIgnoreCase) || s.Equals("yes", StringComparison.OrdinalIgnoreCase) || s == "1";
            return false;
        }
    }

    /// <summary>Bool with an explicit fallback when the key is missing (macshot's `object(forKey:) == nil ? default : bool(forKey:)`).</summary>
    public static bool Bool(string key, bool fallback) => Has(key) ? Bool(key) : fallback;

    public static int Integer(string key) => (int)Math.Clamp(Long(key), int.MinValue, int.MaxValue);
    public static int Integer(string key, int fallback) => Has(key) ? Integer(key) : fallback;

    public static long Long(string key)
    {
        lock (Lock)
        {
            if (!_store.TryGetPropertyValue(key, out var n) || n is not JsonValue v) return 0;
            if (TryNumber(v, out var d)) return double.IsFinite(d) ? (long)Math.Truncate(d) : 0;
            if (v.TryGetValue<bool>(out var b)) return b ? 1 : 0;
            if (v.TryGetValue<string>(out var s) && long.TryParse(s, NumberStyles.Integer, CultureInfo.InvariantCulture, out var p)) return p;
            return 0;
        }
    }

    public static double Double(string key)
    {
        lock (Lock)
        {
            if (!_store.TryGetPropertyValue(key, out var n) || n is not JsonValue v) return 0;
            if (TryNumber(v, out var d)) return d;
            if (v.TryGetValue<bool>(out var b)) return b ? 1 : 0;
            if (v.TryGetValue<string>(out var s) && double.TryParse(s, NumberStyles.Float, CultureInfo.InvariantCulture, out var p)) return p;
            return 0;
        }
    }

    public static double Double(string key, double fallback) => Has(key) ? Double(key) : fallback;
    public static float Float(string key) => (float)Double(key);

    public static string? String(string key)
    {
        lock (Lock)
        {
            if (!_store.TryGetPropertyValue(key, out var n) || n is not JsonValue v) return null;
            if (v.TryGetValue<string>(out var s)) return s;
            if (TryNumber(v, out var d)) return d.ToString(CultureInfo.InvariantCulture);
            if (v.TryGetValue<bool>(out var b)) return b ? "1" : "0";
            return null;
        }
    }

    public static string String(string key, string fallback) => String(key) ?? fallback;

    public static List<string>? StringArray(string key)
    {
        lock (Lock)
        {
            if (!_store.TryGetPropertyValue(key, out var n) || n is not JsonArray a) return null;
            var list = new List<string>(a.Count);
            foreach (var item in a)
            {
                if (item is JsonValue v && v.TryGetValue<string>(out var s)) list.Add(s);
                else return null; // UserDefaults returns nil when any element isn't a string
            }
            return list;
        }
    }

    public static List<int>? IntArray(string key)
    {
        lock (Lock)
        {
            if (!_store.TryGetPropertyValue(key, out var n) || n is not JsonArray a) return null;
            var list = new List<int>(a.Count);
            foreach (var item in a)
            {
                if (item is JsonValue v && TryNumber(v, out var d)) list.Add((int)d);
                else return null;
            }
            return list;
        }
    }

    public static List<double>? DoubleArray(string key)
    {
        lock (Lock)
        {
            if (!_store.TryGetPropertyValue(key, out var n) || n is not JsonArray a) return null;
            var list = new List<double>(a.Count);
            foreach (var item in a)
            {
                if (item is JsonValue v && TryNumber(v, out var d)) list.Add(d);
                else return null;
            }
            return list;
        }
    }

    /// <summary>UserDefaults.data(forKey:). Stored as base64 string.</summary>
    public static byte[]? Data(string key)
    {
        var s = String(key);
        if (s == null) return null;
        try { return Convert.FromBase64String(s); } catch { return null; }
    }

    /// <summary>Arbitrary JSON node (deep copy) for structured values.</summary>
    public static JsonNode? Json(string key)
    {
        lock (Lock) return _store.TryGetPropertyValue(key, out var n) ? n?.DeepClone() : null;
    }

    /// <summary>Deserialize a structured value written with <see cref="SetJson{T}"/>.</summary>
    public static T? Decode<T>(string key)
    {
        var node = Json(key);
        if (node == null) return default;
        try { return node.Deserialize<T>(JsonOptions.Lenient); } catch { return default; }
    }

    /// <summary>Colors are stored as "#AARRGGBB" (macshot archived NSColor data).</summary>
    public static Color? Color(string key)
    {
        var s = String(key);
        return s != null && ColorExtensions.TryParseHex(s, out var c) ? c : null;
    }

    public static IReadOnlyCollection<string> AllKeys() { lock (Lock) return _store.Select(p => p.Key).ToList(); }

    /// <summary>Snapshot of the whole store (settings export).</summary>
    public static JsonObject Snapshot() { lock (Lock) return (JsonObject)_store.DeepClone(); }

    // MARK: - Writes

    public static void Set(string key, bool value) => SetNode(key, JsonValue.Create(value));
    public static void Set(string key, int value) => SetNode(key, JsonValue.Create(value));
    public static void Set(string key, long value) => SetNode(key, JsonValue.Create(value));
    public static void Set(string key, double value) => SetNode(key, double.IsFinite(value) ? JsonValue.Create(value) : JsonValue.Create(0.0));
    public static void Set(string key, string? value) => SetNode(key, value == null ? null : JsonValue.Create(value));
    public static void Set(string key, byte[]? value) => SetNode(key, value == null ? null : JsonValue.Create(Convert.ToBase64String(value)));
    public static void Set(string key, Color value) => SetNode(key, JsonValue.Create(value.ToHexARGB()));
    public static void Set(string key, IEnumerable<string>? value) => SetNode(key, value == null ? null : new JsonArray(value.Select(v => (JsonNode?)JsonValue.Create(v)).ToArray()));
    public static void Set(string key, IEnumerable<int>? value) => SetNode(key, value == null ? null : new JsonArray(value.Select(v => (JsonNode?)JsonValue.Create(v)).ToArray()));
    public static void Set(string key, IEnumerable<double>? value) => SetNode(key, value == null ? null : new JsonArray(value.Select(v => (JsonNode?)JsonValue.Create(v)).ToArray()));
    public static void SetJson<T>(string key, T? value) => SetNode(key, value == null ? null : JsonSerializer.SerializeToNode(value, JsonOptions.Lenient));
    public static void SetNode(string key, JsonNode? node)
    {
        lock (Lock)
        {
            if (node == null) _store.Remove(key);
            else _store[key] = node.Parent == null ? node : node.DeepClone();
            ScheduleSave();
        }
        Changed?.Invoke(key);
        AppNotifications.Post(DidChangeNotification, key);
    }

    /// <summary>Set from an untyped CLR value (bool/int/long/double/string/byte[]/Color/IEnumerable).</summary>
    public static void SetObject(string key, object? value)
    {
        switch (value)
        {
            case null: Remove(key); break;
            case bool b: Set(key, b); break;
            case int i: Set(key, i); break;
            case long l: Set(key, l); break;
            case float f: Set(key, (double)f); break;
            case double d: Set(key, d); break;
            case string s: Set(key, s); break;
            case byte[] bytes: Set(key, bytes); break;
            case Color c: Set(key, c); break;
            case JsonNode n: SetNode(key, n); break;
            case IEnumerable<string> ss: Set(key, ss); break;
            case IEnumerable<int> ii: Set(key, ii); break;
            case IEnumerable<double> dd: Set(key, dd); break;
            default: SetNode(key, JsonSerializer.SerializeToNode(value, value.GetType(), JsonOptions.Lenient)); break;
        }
    }

    public static void Remove(string key) => SetNode(key, null);

    /// <summary>Replace everything (settings import). Writes immediately.</summary>
    public static void ReplaceAll(JsonObject values)
    {
        lock (Lock)
        {
            _store = (JsonObject)values.DeepClone();
            _dirty = true;
        }
        Flush();
        AppNotifications.Post(DidChangeNotification, null);
    }

    private static void ScheduleSave()
    {
        _dirty = true;
        _saveTimer ??= new Timer(_ => Flush(), null, Timeout.Infinite, Timeout.Infinite);
        _saveTimer.Change(250, Timeout.Infinite);
    }

    /// <summary>Writes pending changes now (called on quit).</summary>
    public static void Flush()
    {
        string json;
        string path;
        lock (Lock)
        {
            if (!_dirty) return;
            _dirty = false;
            json = _store.ToJsonString(JsonOptions.Indented);
            path = _path;
        }
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            AtomicFile.WriteAllText(path, json);
        }
        catch (Exception ex)
        {
            Log.Error("Defaults: failed to write settings", ex);
            lock (Lock) _dirty = true;
        }
    }

    /// <summary>
    /// Reads any numeric JsonValue. Values parsed from disk are JsonElement-backed, but values set in this
    /// session are typed (JsonValue of int, long, ...) and only answer TryGetValue for their own type.
    /// </summary>
    internal static bool TryNumber(JsonValue v, out double value)
    {
        if (v.TryGetValue<double>(out value)) return true;
        if (v.TryGetValue<int>(out var i)) { value = i; return true; }
        if (v.TryGetValue<long>(out var l)) { value = l; return true; }
        if (v.TryGetValue<float>(out var f)) { value = f; return true; }
        if (v.TryGetValue<decimal>(out var m)) { value = (double)m; return true; }
        if (v.TryGetValue<uint>(out var ui)) { value = ui; return true; }
        if (v.TryGetValue<ulong>(out var ul)) { value = ul; return true; }
        if (v.TryGetValue<short>(out var sh)) { value = sh; return true; }
        if (v.TryGetValue<byte>(out var by)) { value = by; return true; }
        if (v.GetValueKind() == JsonValueKind.Number &&
            double.TryParse(v.ToJsonString(), NumberStyles.Float, CultureInfo.InvariantCulture, out value)) return true;
        value = 0;
        return false;
    }

    private static object? ToClr(JsonNode n)
    {
        switch (n)
        {
            case JsonValue v:
                if (v.TryGetValue<bool>(out var b)) return b;
                if (v.TryGetValue<long>(out var l)) return l;
                if (v.TryGetValue<int>(out var i)) return (long)i;
                if (TryNumber(v, out var d)) return d;
                if (v.TryGetValue<string>(out var s)) return s;
                return v.ToJsonString();
            case JsonArray a:
                return a.Select(x => x == null ? null : ToClr(x)).ToList();
            case JsonObject o:
                return o.ToDictionary(p => p.Key, p => p.Value == null ? null : ToClr(p.Value));
        }
        return null;
    }
}

public static class JsonOptions
{
    /// <summary>Tolerant options for persisted models: case-insensitive, numbers from strings, unknown fields ignored.</summary>
    public static readonly JsonSerializerOptions Lenient = new()
    {
        PropertyNameCaseInsensitive = true,
        NumberHandling = System.Text.Json.Serialization.JsonNumberHandling.AllowReadingFromString
            | System.Text.Json.Serialization.JsonNumberHandling.AllowNamedFloatingPointLiterals,
        ReadCommentHandling = JsonCommentHandling.Skip,
        AllowTrailingCommas = true,
        IncludeFields = true,
        DefaultIgnoreCondition = System.Text.Json.Serialization.JsonIgnoreCondition.WhenWritingNull,
    };

    public static readonly JsonSerializerOptions Indented = new(Lenient) { WriteIndented = true };
}

/// <summary>Atomic file replacement (write temp in the same folder, then replace).</summary>
public static class AtomicFile
{
    public static void WriteAllText(string path, string contents) => WriteAllBytes(path, System.Text.Encoding.UTF8.GetBytes(contents));

    public static void WriteAllBytes(string path, ReadOnlySpan<byte> bytes)
    {
        var dir = Path.GetDirectoryName(Path.GetFullPath(path))!;
        Directory.CreateDirectory(dir);
        var tmp = Path.Combine(dir, $".{Path.GetFileName(path)}.{Guid.NewGuid():N}.tmp");
        using (var fs = new FileStream(tmp, FileMode.CreateNew, FileAccess.Write, FileShare.None, 1 << 16, FileOptions.WriteThrough))
        {
            fs.Write(bytes);
            fs.Flush(true);
        }
        Publish(tmp, path);
    }

    /// <summary>Moves a fully written temp file over the destination atomically (same volume).</summary>
    public static void Publish(string tempPath, string destination)
    {
        if (File.Exists(destination))
        {
            try { File.Replace(tempPath, destination, null, ignoreMetadataErrors: true); return; }
            catch (IOException) { }
            catch (UnauthorizedAccessException) { }
        }
        File.Move(tempPath, destination, overwrite: true);
    }
}
