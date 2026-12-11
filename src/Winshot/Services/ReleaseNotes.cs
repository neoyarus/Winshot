using System.Text;
using System.Text.RegularExpressions;

namespace Winshot;

/// <summary>
/// The Markdown a GitHub release's notes are written in, read into headings, paragraphs and list items for the
/// update window (Sparkle shows macshot's appcast notes as HTML). Covers what release notes use: #–###### headings,
/// "-", "*", "+" and "1." list items, **bold**, *italic*, `code`, [links](https://…) and bare https:// links.
/// Anything else stays as written.
/// </summary>
internal static partial class ReleaseNotes
{
    internal enum BlockKind { Heading, Paragraph, ListItem }

    /// <param name="Level">The heading's level (1–6), or 0.</param>
    /// <param name="Marker">The list item's marker ("•" or "1."), or null.</param>
    internal sealed record Block(BlockKind Kind, IReadOnlyList<Span> Spans, int Level = 0, string? Marker = null)
    {
        public string Text => string.Concat(Spans.Select(span => span.Text));
    }

    /// <param name="Link">An http or https address the text opens, or null.</param>
    internal sealed record Span(string Text, bool Bold = false, bool Italic = false, bool Code = false, string? Link = null);

    internal static IReadOnlyList<Block> Parse(string? markdown)
    {
        var blocks = new List<Block>();
        if (string.IsNullOrWhiteSpace(markdown)) return blocks;
        var text = Comment().Replace(markdown.ReplaceLineEndings("\n"), "");

        BlockKind? kind = null;
        string? marker = null;
        var lines = new StringBuilder();
        void Finish()
        {
            if (kind is { } finished && lines.Length > 0)
                blocks.Add(new Block(finished, Inline(lines.ToString()), Marker: marker));
            kind = null;
            marker = null;
            lines.Clear();
        }

        foreach (var raw in text.Split('\n'))
        {
            var line = raw.TrimEnd();
            if (line.Trim().Length == 0) { Finish(); continue; }
            if (Heading().Match(line) is { Success: true } heading)
            {
                Finish();
                blocks.Add(new Block(BlockKind.Heading, Inline(heading.Groups[2].Value), Level: heading.Groups[1].Length));
                continue;
            }
            if (Item().Match(line) is { Success: true } item)
            {
                Finish();
                kind = BlockKind.ListItem;
                var bullet = item.Groups[1].Value;
                marker = char.IsDigit(bullet[0]) ? bullet[..^1] + "." : "•";
                lines.Append(item.Groups[2].Value.Trim());
                continue;
            }
            // Any other line continues the list item or paragraph above it, as in Markdown.
            kind ??= BlockKind.Paragraph;
            if (lines.Length > 0) lines.Append(' ');
            lines.Append(line.Trim());
        }
        Finish();
        return blocks;
    }

    /// <summary>The text's bold, italic, code and link runs.</summary>
    internal static IReadOnlyList<Span> Inline(string text)
    {
        var spans = new List<Span>();
        var plain = new StringBuilder();
        bool bold = false, italic = false;
        void Flush()
        {
            if (plain.Length == 0) return;
            spans.Add(new Span(plain.ToString(), bold, italic));
            plain.Clear();
        }

        for (int i = 0; i < text.Length;)
        {
            char c = text[i];
            if (c == '\\' && i + 1 < text.Length && (char.IsPunctuation(text[i + 1]) || char.IsSymbol(text[i + 1])))
            {
                plain.Append(text[i + 1]);
                i += 2;
                continue;
            }
            if (c == '`' && text.IndexOf('`', i + 1) is var close and > 0)
            {
                Flush();
                spans.Add(new Span(text[(i + 1)..close], bold, italic, Code: true));
                i = close + 1;
                continue;
            }
            if ((Starts(text, i, "**") || Starts(text, i, "__")) && (bold || text.IndexOf(text.Substring(i, 2), i + 2, StringComparison.Ordinal) > i + 2))
            {
                Flush();
                bold = !bold;
                i += 2;
                continue;
            }
            // A single * opens italic before a word and closes it after one; "2 * 3" and a lone * stay as written.
            if (c == '*' && (italic ? i > 0 && !char.IsWhiteSpace(text[i - 1])
                    : i + 1 < text.Length && !char.IsWhiteSpace(text[i + 1]) && text.IndexOf('*', i + 2) > i + 1))
            {
                Flush();
                italic = !italic;
                i++;
                continue;
            }
            if (c == '[' && Link().Match(text, i) is { Success: true, Index: var at } link && at == i)
            {
                Flush();
                spans.Add(new Span(link.Groups[1].Value, bold, italic, Link: WebAddress(link.Groups[2].Value)));
                i += link.Length;
                continue;
            }
            if ((i == 0 || !char.IsLetterOrDigit(text[i - 1])) && Address().Match(text, i) is { Success: true, Index: var start } address && start == i)
            {
                // Sentence punctuation after an address isn't part of it.
                var url = address.Value.TrimEnd('.', ',', ';', ':', '!', '?', ')', '\'', '"');
                Flush();
                spans.Add(new Span(url, bold, italic, Link: url));
                i += url.Length;
                continue;
            }
            plain.Append(c);
            i++;
        }
        Flush();
        return spans;
    }

    private static bool Starts(string text, int index, string value) => string.CompareOrdinal(text, index, value, 0, value.Length) == 0;

    /// <summary>Only web addresses open from the notes.</summary>
    private static string? WebAddress(string url) =>
        Uri.TryCreate(url.Trim(), UriKind.Absolute, out var uri) && (uri.Scheme == Uri.UriSchemeHttps || uri.Scheme == Uri.UriSchemeHttp)
            ? uri.AbsoluteUri : null;

    [GeneratedRegex(@"<!--.*?-->", RegexOptions.Singleline)]
    private static partial Regex Comment();

    [GeneratedRegex(@"^\s{0,3}(#{1,6})\s+(.*?)(\s+#+)?\s*$")]
    private static partial Regex Heading();

    [GeneratedRegex(@"^\s{0,3}([-*+]|\d{1,9}[.)])\s+(.*)$")]
    private static partial Regex Item();

    [GeneratedRegex(@"\G\[([^\]]+)\]\(([^)\s]+)\)")]
    private static partial Regex Link();

    [GeneratedRegex(@"\Ghttps?://[^\s<>()]+")]
    private static partial Regex Address();
}
