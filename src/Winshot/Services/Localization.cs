using System.Globalization;
using System.Reflection;
using System.Text;

namespace Winshot;

/// <summary>
/// Port of macshot's LanguageManager + global <c>L("…")</c> lookup.
/// The 40 macshot <c>Localizable.strings</c> files are embedded as resources and parsed at
/// runtime. Keys are the English text. Every looked-up string passes through
/// <see cref="PlatformText.Adapt"/>, which performs the few unavoidable macOS → Windows
/// substitutions (app name, Finder → File Explorer, ⌘ → Ctrl, …) in one place.
/// </summary>
public static class Localization
{
    /// <summary>Shorthand for localized string lookup (Swift: <c>L(_:)</c>).</summary>
    public static string L(string key) => LanguageManager.Shared.LocalizedString(key);

    /// <summary>
    /// Swift <c>String(format: L("…"), args…)</c>. Supports the printf subset used by macshot:
    /// %@ %d %i %ld %lld %u %lu %f %.Nf %s %% and positional forms like %1$@ / %2$d.
    /// </summary>
    public static string LF(string key, params object?[] args) => Printf.Format(L(key), args);
}

public sealed class LanguageManager
{
    private static readonly Lazy<LanguageManager> _shared = new(() => new LanguageManager());
    public static LanguageManager Shared => _shared.Value;

    /// <summary>Posted (via <see cref="AppNotifications"/>) when the UI language changes.</summary>
    public const string ChangedNotification = "LanguageManagerDidChange";

    /// <summary>Language code → display name (in that language). Same list as macshot.</summary>
    public static readonly (string Code, string Name)[] AvailableLanguages =
    [
        ("system", "System Default"),
        ("ar", "العربية"),
        ("bg", "Български"),
        ("bn", "বাংলা"),
        ("ca", "Català"),
        ("cs", "Čeština"),
        ("da", "Dansk"),
        ("de", "Deutsch"),
        ("el", "Ελληνικά"),
        ("en", "English"),
        ("es", "Español"),
        ("fa", "فارسی"),
        ("fi", "Suomi"),
        ("fil", "Filipino"),
        ("fr", "Français"),
        ("he", "עברית"),
        ("hi", "हिन्दी"),
        ("hr", "Hrvatski"),
        ("hu", "Magyar"),
        ("id", "Bahasa Indonesia"),
        ("it", "Italiano"),
        ("ja", "日本語"),
        ("ko", "한국어"),
        ("ms", "Bahasa Melayu"),
        ("nb", "Norsk bokmål"),
        ("nl", "Nederlands"),
        ("pl", "Polski"),
        ("pt", "Português"),
        ("pt-BR", "Português (Brasil)"),
        ("ro", "Română"),
        ("ru", "Русский"),
        ("sk", "Slovenčina"),
        ("sr", "Српски"),
        ("sv", "Svenska"),
        ("ta", "தமிழ்"),
        ("th", "ไทย"),
        ("tr", "Türkçe"),
        ("uk", "Українська"),
        ("vi", "Tiếng Việt"),
        ("zh-Hans", "简体中文"),
        ("zh-Hant", "繁體中文"),
    ];

    private readonly object _lock = new();
    private Dictionary<string, string> _table = new(StringComparer.Ordinal);
    private Dictionary<string, string> _english = new(StringComparer.Ordinal);
    private readonly Dictionary<string, string> _adaptedCache = new(StringComparer.Ordinal);

    private LanguageManager()
    {
        _english = LoadTable("en") ?? new(StringComparer.Ordinal);
        Reload();
    }

    /// <summary>The active language code. "system" means follow the Windows display language.</summary>
    public string CurrentLanguage
    {
        get => Defaults.String("appLanguage") ?? "system";
        set
        {
            Defaults.Set("appLanguage", value);
            Reload();
            AppNotifications.Post(ChangedNotification);
        }
    }

    /// <summary>Resolves the actual language code (never "system").</summary>
    public string ResolvedLanguage
    {
        get
        {
            var lang = CurrentLanguage;
            if (lang != "system") return lang;
            var supported = AvailableLanguages.Select(l => l.Code).Where(c => c != "system").ToHashSet(StringComparer.OrdinalIgnoreCase);
            foreach (var preferred in PreferredLanguages())
            {
                var normalized = preferred.Replace('_', '-');
                var exact = supported.FirstOrDefault(s => string.Equals(s, normalized, StringComparison.OrdinalIgnoreCase));
                if (exact != null) return exact;
                var parts = normalized.Split('-');
                if (parts.Length >= 2)
                {
                    // zh-Hans-CN → zh-Hans; zh-CN / zh-SG → zh-Hans; zh-TW / zh-HK → zh-Hant
                    var withScript = $"{parts[0]}-{parts[1]}";
                    var ws = supported.FirstOrDefault(s => string.Equals(s, withScript, StringComparison.OrdinalIgnoreCase));
                    if (ws != null) return ws;
                    if (parts[0].Equals("zh", StringComparison.OrdinalIgnoreCase))
                    {
                        var region = parts[1].ToUpperInvariant();
                        return region is "TW" or "HK" or "MO" ? "zh-Hant" : "zh-Hans";
                    }
                    if (parts[0].Equals("pt", StringComparison.OrdinalIgnoreCase) && parts[1].Equals("BR", StringComparison.OrdinalIgnoreCase))
                        return "pt-BR";
                }
                var baseLang = parts[0];
                if (baseLang.Equals("no", StringComparison.OrdinalIgnoreCase) || baseLang.Equals("nn", StringComparison.OrdinalIgnoreCase)) baseLang = "nb";
                var b = supported.FirstOrDefault(s => string.Equals(s, baseLang, StringComparison.OrdinalIgnoreCase));
                if (b != null) return b;
            }
            return "en";
        }
    }

    /// <summary>True when the resolved UI language is right-to-left (Arabic, Hebrew, Persian).</summary>
    public bool IsRightToLeft => ResolvedLanguage is "ar" or "he" or "fa";

    private static IEnumerable<string> PreferredLanguages()
    {
        // Windows user language list (Settings → Time & language), most preferred first.
        IReadOnlyList<string>? list = null;
        try { list = global::Windows.System.UserProfile.GlobalizationPreferences.Languages; } catch { }
        if (list != null) foreach (var l in list) yield return l;
        yield return CultureInfo.CurrentUICulture.Name;
    }

    public string LocalizedString(string key)
    {
        lock (_lock)
        {
            if (_adaptedCache.TryGetValue(key, out var cached)) return cached;
            string value;
            if (_table.TryGetValue(key, out var v)) value = v;
            else if (_english.TryGetValue(key, out var e)) value = e;
            else value = key;
            var adapted = PlatformText.Adapt(key, value);
            _adaptedCache[key] = adapted;
            return adapted;
        }
    }

    private void Reload()
    {
        var lang = ResolvedLanguage;
        var table = LoadTable(lang) ?? _english;
        lock (_lock)
        {
            _table = table;
            _adaptedCache.Clear();
        }
        PlatformText.CurrentLanguage = lang;
    }

    private static Dictionary<string, string>? LoadTable(string lang)
    {
        var asm = Assembly.GetExecutingAssembly();
        using var stream = asm.GetManifestResourceStream($"Localization.{lang}.strings");
        if (stream == null) return null;
        using var reader = new StreamReader(stream, Encoding.UTF8, detectEncodingFromByteOrderMarks: true);
        return StringsFileParser.Parse(reader.ReadToEnd());
    }
}

/// <summary>Parser for Apple <c>.strings</c> files: <c>"key" = "value";</c> with C comments.</summary>
public static class StringsFileParser
{
    public static Dictionary<string, string> Parse(string text)
    {
        var result = new Dictionary<string, string>(StringComparer.Ordinal);
        int i = 0, n = text.Length;
        while (i < n)
        {
            SkipWhitespaceAndComments(text, ref i);
            if (i >= n) break;
            if (text[i] != '"') { i++; continue; }
            var key = ReadQuoted(text, ref i);
            SkipWhitespaceAndComments(text, ref i);
            if (i >= n || text[i] != '=') continue;
            i++;
            SkipWhitespaceAndComments(text, ref i);
            if (i >= n || text[i] != '"') continue;
            var value = ReadQuoted(text, ref i);
            SkipWhitespaceAndComments(text, ref i);
            if (i < n && text[i] == ';') i++;
            if (key != null && value != null) result[key] = value;
        }
        return result;
    }

    private static void SkipWhitespaceAndComments(string t, ref int i)
    {
        while (i < t.Length)
        {
            if (char.IsWhiteSpace(t[i])) { i++; continue; }
            if (t[i] == '/' && i + 1 < t.Length && t[i + 1] == '*')
            {
                var end = t.IndexOf("*/", i + 2, StringComparison.Ordinal);
                i = end < 0 ? t.Length : end + 2;
                continue;
            }
            if (t[i] == '/' && i + 1 < t.Length && t[i + 1] == '/')
            {
                var end = t.IndexOf('\n', i);
                i = end < 0 ? t.Length : end + 1;
                continue;
            }
            break;
        }
    }

    private static string? ReadQuoted(string t, ref int i)
    {
        if (t[i] != '"') return null;
        i++;
        var sb = new StringBuilder();
        while (i < t.Length)
        {
            char c = t[i++];
            if (c == '"') return sb.ToString();
            if (c == '\\' && i < t.Length)
            {
                char e = t[i++];
                switch (e)
                {
                    case 'n': sb.Append('\n'); break;
                    case 't': sb.Append('\t'); break;
                    case 'r': sb.Append('\r'); break;
                    case '"': sb.Append('"'); break;
                    case '\\': sb.Append('\\'); break;
                    case 'U':
                    case 'u':
                        if (i + 4 <= t.Length && int.TryParse(t.AsSpan(i, 4), NumberStyles.HexNumber, null, out var cp))
                        {
                            sb.Append((char)cp);
                            i += 4;
                        }
                        break;
                    default: sb.Append(e); break;
                }
            }
            else sb.Append(c);
        }
        return sb.ToString();
    }
}

/// <summary>Minimal printf/NSString-format implementation for ported <c>String(format:)</c> calls.</summary>
public static class Printf
{
    public static string Format(string format, params object?[] args)
    {
        var sb = new StringBuilder(format.Length + 16);
        int argIndex = 0;
        for (int i = 0; i < format.Length; i++)
        {
            char c = format[i];
            if (c != '%' || i + 1 >= format.Length) { sb.Append(c); continue; }
            int j = i + 1;
            if (format[j] == '%') { sb.Append('%'); i = j; continue; }

            // Positional: %1$@
            int? position = null;
            int k = j;
            while (k < format.Length && char.IsDigit(format[k])) k++;
            if (k < format.Length && k > j && format[k] == '$')
            {
                position = int.Parse(format.AsSpan(j, k - j), CultureInfo.InvariantCulture) - 1;
                j = k + 1;
            }
            // Flags / width / precision
            bool leftAlign = false, zeroPad = false, plus = false;
            while (j < format.Length && "-0+ #'".IndexOf(format[j]) >= 0)
            {
                if (format[j] == '-') leftAlign = true;
                if (format[j] == '0') zeroPad = true;
                if (format[j] == '+') plus = true;
                j++;
            }
            int width = 0;
            while (j < format.Length && char.IsDigit(format[j])) { width = width * 10 + (format[j] - '0'); j++; }
            int precision = -1;
            if (j < format.Length && format[j] == '.')
            {
                j++;
                precision = 0;
                while (j < format.Length && char.IsDigit(format[j])) { precision = precision * 10 + (format[j] - '0'); j++; }
            }
            // Length modifiers
            while (j < format.Length && "hlqLzjt".IndexOf(format[j]) >= 0) j++;
            if (j >= format.Length) { sb.Append(format, i, format.Length - i); break; }
            char conv = format[j];
            object? arg = null;
            int idx = position ?? argIndex++;
            if (idx >= 0 && idx < args.Length) arg = args[idx];
            string piece = conv switch
            {
                '@' or 's' or 'S' => arg?.ToString() ?? "(null)",
                'd' or 'i' or 'u' or 'D' or 'U' => FormatInteger(arg, plus),
                'f' or 'F' => FormatDouble(arg, precision < 0 ? 6 : precision, "F", plus),
                'e' or 'E' => Convert.ToDouble(arg ?? 0, CultureInfo.CurrentCulture).ToString((conv == 'e' ? "e" : "E") + (precision < 0 ? 6 : precision), CultureInfo.CurrentCulture),
                'g' or 'G' => Convert.ToDouble(arg ?? 0, CultureInfo.CurrentCulture).ToString(precision < 0 ? "G" : "G" + Math.Max(1, precision), CultureInfo.CurrentCulture),
                'x' => Convert.ToInt64(arg ?? 0, CultureInfo.InvariantCulture).ToString("x", CultureInfo.InvariantCulture),
                'X' => Convert.ToInt64(arg ?? 0, CultureInfo.InvariantCulture).ToString("X", CultureInfo.InvariantCulture),
                'c' => arg is char ch ? ch.ToString() : ((char)Convert.ToInt32(arg ?? 0, CultureInfo.InvariantCulture)).ToString(),
                _ => format.Substring(i, j - i + 1),
            };
            if (width > piece.Length)
            {
                piece = leftAlign ? piece.PadRight(width) : piece.PadLeft(width, zeroPad && conv != '@' ? '0' : ' ');
            }
            sb.Append(piece);
            i = j;
        }
        return sb.ToString();
    }

    private static string FormatInteger(object? arg, bool plus)
    {
        long v = arg switch
        {
            null => 0,
            double d => (long)d,
            float f => (long)f,
            decimal m => (long)m,
            _ => Convert.ToInt64(arg, CultureInfo.InvariantCulture),
        };
        var s = v.ToString(CultureInfo.InvariantCulture);
        return plus && v >= 0 ? "+" + s : s;
    }

    private static string FormatDouble(object? arg, int precision, string spec, bool plus)
    {
        double v = arg == null ? 0 : Convert.ToDouble(arg, CultureInfo.InvariantCulture);
        // NSString formatting with a locale-less format uses '.' as decimal separator.
        var s = v.ToString(spec + precision, CultureInfo.InvariantCulture);
        return plus && v >= 0 ? "+" + s : s;
    }
}
