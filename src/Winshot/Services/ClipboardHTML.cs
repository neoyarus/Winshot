using System.Globalization;
using System.Net;
using System.Text;
using System.Text.RegularExpressions;
using AngleSharp.Dom;
using AngleSharp.Html.Parser;

namespace Winshot;

/// <summary>Copies only allowed local formatting into a new document.</summary>
public static partial class ClipboardHTML
{
    public const int MaximumInputBytes = 2 * 1024 * 1024;
    private static readonly HashSet<string> Tags =
    [
        "p", "div", "span", "b", "strong", "i", "em", "u", "s", "del", "strike", "sub", "sup", "code", "pre", "blockquote",
        "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "li", "table", "thead", "tbody", "tfoot", "tr", "td", "th", "br", "hr"
    ];
    private static readonly HashSet<string> Excluded =
    [
        "head", "script", "style", "iframe", "object", "embed", "video", "audio", "picture", "img", "link", "source", "track",
        "input", "svg", "math", "template"
    ];
    internal sealed record Node(string Tag, string Text, Dictionary<string, string> Attributes, List<Node> Children);

    public static byte[] Sanitized(byte[] data, int maximumCharacters)
    {
        var root = Parse(data, maximumCharacters);
        if (root is null) return [];
        var buffer = new StringBuilder("<!DOCTYPE html><html><head><meta charset=\"utf-8\"></head><body>");
        foreach (var node in root.Children) Append(node);
        buffer.Append("</body></html>");
        return Encoding.UTF8.GetBytes(buffer.ToString());

        void Append(Node node)
        {
            if (node.Tag == "#text") { buffer.Append(WebUtility.HtmlEncode(node.Text)); return; }
            if (node.Tag == "") { foreach (var child in node.Children) Append(child); return; }
            buffer.Append('<').Append(node.Tag);
            foreach (var (name, value) in node.Attributes)
                buffer.Append(' ').Append(name).Append("=\"").Append(WebUtility.HtmlEncode(value)).Append('"');
            buffer.Append('>');
            if (node.Tag is "hr" or "br") return;
            foreach (var child in node.Children) Append(child);
            buffer.Append("</").Append(node.Tag).Append('>');
        }
    }

    internal static Node? Parse(byte[] data, int maximumCharacters)
    {
        if (data.Length == 0 || data.Length > MaximumInputBytes || maximumCharacters <= 0) return null;
        string text = ReadFragment(data);
        if (text.Contains("<!ENTITY", StringComparison.OrdinalIgnoreCase)) return null;
        // Standalone parser: no browsing context, resource loader, CSS engine or scripting.
        using var document = new HtmlParser(new HtmlParserOptions { IsScripting = false }).ParseDocument(text);
        if (document.Body is not { } body) return null;
        int remaining = maximumCharacters, nodes = 20_000;
        bool clipped = false;
        var root = new Node("", "", [], []);
        foreach (var child in body.ChildNodes)
        {
            if (Read(child, 0) is { } node) root.Children.Add(node);
            if (clipped) break;
        }
        if (clipped) root.Children.Add(new Node("p", "", [], [new Node("#text", "…", [], [])]));
        return root;

        Node? Read(INode node, int depth)
        {
            if (depth > 64 || --nodes < 0 || remaining <= 0) { clipped = true; return null; }
            if (node is IText plain)
            {
                string value = plain.Data;
                if (value.Length > remaining)
                {
                    value = TruncateUtf16(value, remaining);
                    clipped = true;
                }
                remaining -= value.Length;
                return new Node("#text", value, [], []);
            }
            if (node is not IElement element || Excluded.Contains(element.LocalName)) return null;
            string tag = element.LocalName is "a" or "font" ? "span" : element.LocalName;
            var result = new Node(Tags.Contains(tag) ? tag : "", "", [], []);
            if (result.Tag.Length > 0)
            {
                var declarations = SafeStyle(element.GetAttribute("style") ?? "");
                Set("color", SafeColor(element.GetAttribute("color")));
                Set("background-color", SafeColor(element.GetAttribute("bgcolor")));
                string? alignment = element.GetAttribute("align")?.ToLowerInvariant();
                if (alignment is "left" or "right" or "center" or "justify") Set("text-align", alignment);
                if (declarations.Count > 0)
                    result.Attributes["style"] = string.Join(";", declarations.Select(pair => $"{pair.Key}:{pair.Value}"));
                foreach (string name in new[] { "colspan", "rowspan", "start" })
                    if (int.TryParse(element.GetAttribute(name), out int value) && value is >= 1 and <= 100)
                        result.Attributes[name] = value.ToString(CultureInfo.InvariantCulture);

                void Set(string name, string? value)
                {
                    if (value is not null) declarations[name] = value;
                }
            }
            foreach (var child in element.ChildNodes)
            {
                if (Read(child, depth + 1) is { } childNode) result.Children.Add(childNode);
                if (clipped) break;
            }
            return result;
        }
    }

    internal static string TruncateUtf16(string value, int limit)
    {
        if (value.Length <= limit) return value;
        int offset = 0;
        var enumerator = StringInfo.GetTextElementEnumerator(value);
        while (enumerator.MoveNext())
        {
            int end = enumerator.ElementIndex + enumerator.GetTextElement().Length;
            if (end > limit) break;
            offset = end;
        }
        return value[..offset];
    }

    private static string ReadFragment(byte[] data)
    {
        if (data.AsSpan().StartsWith("Version:"u8))
        {
            string header = Encoding.ASCII.GetString(data, 0, Math.Min(data.Length, 1024));
            if (Offset("StartFragment", out int start) && Offset("EndFragment", out int end) &&
                start >= 0 && end >= start && end <= data.Length)
                return Encoding.UTF8.GetString(data, start, end - start);

            bool Offset(string label, out int offset)
            {
                int index = header.IndexOf(label + ":", StringComparison.OrdinalIgnoreCase);
                offset = 0;
                if (index < 0) return false;
                int first = index + label.Length + 1, stop = header.IndexOf('\n', first);
                return stop > first && int.TryParse(header.AsSpan(first, stop - first), out offset);
            }
        }
        if (data.AsSpan().StartsWith(new byte[] { 0xff, 0xfe })) return Encoding.Unicode.GetString(data, 2, data.Length - 2);
        if (data.AsSpan().StartsWith(new byte[] { 0xfe, 0xff })) return Encoding.BigEndianUnicode.GetString(data, 2, data.Length - 2);
        try { return new UTF8Encoding(false, true).GetString(data).TrimStart('\uFEFF'); }
        catch (DecoderFallbackException) { return Encoding.Latin1.GetString(data); }
    }

    internal static Dictionary<string, string> SafeStyle(string input)
    {
        var result = new Dictionary<string, string>(StringComparer.Ordinal);
        foreach (string declaration in input.Split(';', StringSplitOptions.RemoveEmptyEntries).Take(32))
        {
            int colon = declaration.IndexOf(':');
            if (colon < 0) continue;
            string key = declaration[..colon].Trim().ToLowerInvariant(), value = declaration[(colon + 1)..].Trim();
            if (value.Length is 0 or > 128) continue;
            string lower = value.ToLowerInvariant();
            string? safeValue = key switch
            {
                "color" or "background-color" => SafeColor(value),
                "font-weight" when lower is "normal" or "bold" or "100" or "200" or "300" or "400" or "500" or "600" or "700" or "800" or "900" => lower,
                "font-style" when lower is "normal" or "italic" or "oblique" => lower,
                "font-family" when FamilyPattern().IsMatch(value) => value,
                "font-size" => FontSize(lower),
                "text-align" when lower is "left" or "right" or "center" or "justify" or "start" or "end" => lower,
                "text-decoration" when lower.Split(' ', StringSplitOptions.RemoveEmptyEntries)
                    .All(word => word is "none" or "underline" or "line-through" or "overline") => lower,
                "white-space" when lower is "normal" or "pre" or "pre-wrap" or "pre-line" => lower,
                _ => null
            };
            if (safeValue is not null) result[key] = safeValue;
        }
        return result;
    }

    private static string? FontSize(string value)
    {
        foreach (var (unit, multiplier) in new[] { ("px", .75), ("pt", 1d), ("em", 12d), ("%", .12) })
            if (value.EndsWith(unit, StringComparison.Ordinal) && double.TryParse(value[..^unit.Length],
                NumberStyles.Float, CultureInfo.InvariantCulture, out double size) && double.IsFinite(size) && size > 0)
                return Math.Clamp(size * multiplier, 6, 96).ToString("0.###", CultureInfo.InvariantCulture) + "pt";
        return null;
    }

    private static string? SafeColor(string? input)
    {
        string? color = input?.Trim().ToLowerInvariant();
        if (color is null || color.Length > 80) return null;
        if (ColorPattern().IsMatch(color)) return color;
        return TryRgb(color, out _) ? color : null;
    }

    internal static bool TryRgb(string value, out Color color)
    {
        color = default;
        var match = RgbPattern().Match(value);
        if (!match.Success) return false;
        string[] components = match.Groups[2].Value.Split(',');
        if (components.Length != (match.Groups[1].Value == "rgba" ? 4 : 3)) return false;
        Span<byte> values = stackalloc byte[4];
        values[3] = 255;
        for (int i = 0; i < components.Length; i++)
        {
            double max = i == 3 ? 1 : 255;
            if (!double.TryParse(components[i], NumberStyles.Float, CultureInfo.InvariantCulture, out double number) ||
                !double.IsFinite(number) || number < 0 || number > max) return false;
            values[i] = (byte)Math.Round(i == 3 ? number * 255 : number);
        }
        color = Color.FromArgb(values[3], values[0], values[1], values[2]);
        return true;
    }

    [GeneratedRegex(@"^[\p{L}\p{Nd} ,\-.'""_]+$")]
    private static partial Regex FamilyPattern();
    [GeneratedRegex(@"^(#[0-9a-f]{3,4}|#[0-9a-f]{6}|#[0-9a-f]{8}|[a-z]{1,24})$")]
    private static partial Regex ColorPattern();
    [GeneratedRegex(@"^(rgba?)\(([^()]*)\)$")]
    private static partial Regex RgbPattern();
}
