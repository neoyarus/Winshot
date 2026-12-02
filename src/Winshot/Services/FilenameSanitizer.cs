using System.Globalization;
using System.Text;

namespace Winshot;

public static class FilenameSanitizer
{
    public static string Sanitize(string value, int maximumBytes = 200)
    {
        if (maximumBytes <= 0) return "";
        var cleaned = new StringBuilder(value.Length);
        foreach (var rune in value.EnumerateRunes())
        {
            if (rune.Value is '/' or '\\' or ':' or '|' or '\0' or '<' or '>' or '"' or '?' or '*')
                cleaned.Append('-');
            else if (Rune.GetUnicodeCategory(rune) != UnicodeCategory.Control)
                cleaned.Append(rune.ToString());
        }

        string component = Fit(cleaned.ToString().Trim(), maximumBytes);
        string device = component.Split('.')[0].TrimEnd().ToUpperInvariant();
        bool reserved = device is "CON" or "PRN" or "AUX" or "NUL" or "CONIN$" or "CONOUT$" ||
            device.Length == 4 && (device.StartsWith("COM") || device.StartsWith("LPT")) &&
            "123456789¹²³".Contains(device[^1]);
        return reserved ? Fit("_" + component, maximumBytes) : component;
    }

    private static string Fit(string value, int maximumBytes)
    {
        var result = new StringBuilder();
        int bytes = 0;
        var elements = StringInfo.GetTextElementEnumerator(value);
        while (elements.MoveNext())
        {
            string element = elements.GetTextElement();
            int length = Encoding.UTF8.GetByteCount(element);
            if (length > maximumBytes - bytes) break;
            result.Append(element);
            bytes += length;
        }
        while (result.Length > 0 && (result[^1] == '.' || char.IsWhiteSpace(result[^1]))) result.Length--;
        return result.ToString();
    }
}
