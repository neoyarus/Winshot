using System.Windows.Documents;
using System.Text;

namespace Winshot;

public sealed record AttributedTextRun(string Text, string? FontFamily = null, double? FontSize = null,
    bool Bold = false, bool Italic = false, bool Underline = false, bool Strikethrough = false, Color? Foreground = null);

public sealed class AttributedText(IEnumerable<AttributedTextRun> runs, TextAlignment alignment = TextAlignment.Left)
{
    private const string RunDestination = @"{\*\winshotruns ";

    public List<AttributedTextRun> Runs { get; } = runs.ToList();
    public TextAlignment Alignment { get; set; } = alignment;
    public string Text => string.Concat(Runs.Select(run => run.Text));

    public AttributedText Clone() => new(Runs, Alignment);

    // Preserve exact run data in an RTF destination that other readers ignore.
    // RTF itself rounds font sizes and cannot express translucent ink.
    public byte[] ToRtf()
    {
        var document = ToDocument();
        using var stream = new MemoryStream();
        new TextRange(document.ContentStart, document.ContentEnd).Save(stream, DataFormats.Rtf);
        var value = new ModelRtfRuns(Alignment, Runs.Select(run => new ModelRtfRun(run.Text, run.FontFamily,
            run.FontSize, run.Bold, run.Italic, run.Underline, run.Strikethrough, run.Foreground?.ToHexARGB())).ToArray());
        var metadata = Encoding.ASCII.GetBytes(RunDestination + Convert.ToBase64String(JsonSerializer.SerializeToUtf8Bytes(value)) + "}");
        var rtf = stream.GetBuffer().AsSpan(0, (int)stream.Length);
        int insert = rtf.LastIndexOf((byte)'}');
        if (insert < 0 || rtf.Length + metadata.Length > SavedCaptureValidation.MaximumRTFBytes)
            throw new InvalidOperationException("Rich text exceeds the supported RTF size.");
        return [.. rtf[..insert], .. metadata, .. rtf[insert..]];
    }

    public static AttributedText? FromRtf(byte[] rtf)
    {
        if (rtf.Length > SavedCaptureValidation.MaximumRTFBytes || !rtf.AsSpan().StartsWith(@"{\rtf"u8))
            return null;
        try
        {
            // Older records contain ordinary RTF, so they use WPF's importer.
            var marker = Encoding.ASCII.GetBytes(RunDestination);
            int start = rtf.AsSpan().LastIndexOf(marker);
            if (start >= 0)
            {
                var tail = rtf.AsSpan(start + marker.Length);
                int length = tail.IndexOf((byte)'}');
                if (length < 0)
                    return null;
                var metadata = Convert.FromBase64String(Encoding.ASCII.GetString(tail[..length]));
                if (JsonSerializer.Deserialize<ModelRtfRuns>(metadata) is not { Runs: { } runs } value ||
                    runs.Any(run => run is null))
                    return null;
                return new AttributedText(runs.Select(run => new AttributedTextRun(run.Text ?? "", run.FontFamily,
                    run.FontSize is { } size ? SavedCaptureValidation.Bounded(size, 1, 4096, 20) : null,
                    run.Bold, run.Italic, run.Underline, run.Strikethrough,
                    ColorExtensions.TryParseHex(run.Foreground, out var ink) ? ink : null)),
                    Enum.IsDefined(value.Alignment) ? value.Alignment : TextAlignment.Left);
            }

            var document = NewDocument();
            using var stream = new MemoryStream(rtf, writable: false);
            new TextRange(document.ContentStart, document.ContentEnd).Load(stream, DataFormats.Rtf);
            return FromDocument(document);
        }
        catch (Exception e) when (e is ArgumentException or IOException or InvalidOperationException or FormatException or JsonException or
                                    System.Runtime.InteropServices.COMException)
        {
            return null;
        }
    }

    internal static FlowDocument NewDocument() => new()
    {
        PagePadding = new Thickness(4),
        FontFamily = UIFonts.System,
        FontSize = 20
    };

    internal FlowDocument ToDocument()
    {
        var document = NewDocument();
        document.TextAlignment = Alignment;
        var paragraph = new Paragraph { TextAlignment = Alignment, Margin = new Thickness(0) };
        document.Blocks.Add(paragraph);
        foreach (var item in Runs)
        {
            var family = OutlineTextRenderer.Font(item.FontFamily);
            var size = SavedCaptureValidation.Bounded(item.FontSize ?? 20, 1, 4096, 20);
            var decorations = OutlineTextRenderer.Decorations(item.Underline, item.Strikethrough);
            var brush = (item.Foreground ?? Colors.Black).ToBrush();

            void Append(Inline inline)
            {
                inline.FontFamily = family;
                inline.FontSize = size;
                inline.FontWeight = item.Bold ? FontWeights.Bold : FontWeights.Normal;
                inline.FontStyle = item.Italic ? FontStyles.Italic : FontStyles.Normal;
                inline.TextDecorations = decorations;
                inline.Foreground = brush;
                paragraph.Inlines.Add(inline);
            }

            var lines = item.Text.ReplaceLineEndings("\n").Split('\n');
            for (int i = 0; i < lines.Length; i++)
            {
                if (i > 0)
                    Append(new LineBreak());
                if (lines[i].Length > 0)
                    Append(new Run(lines[i]));
            }
        }
        return document;
    }

    internal static AttributedText FromDocument(FlowDocument document)
    {
        List<AttributedTextRun> runs = [];
        void Add(AttributedTextRun run)
        {
            if (string.IsNullOrEmpty(run.Text))
                return;
            if (runs.Count > 0 && runs[^1] == run with { Text = runs[^1].Text })
                runs[^1] = runs[^1] with { Text = runs[^1].Text + run.Text };
            else
                runs.Add(run);
        }

        static AttributedTextRun ReadRun(Inline inline, string text)
        {
            bool underline = false, strikethrough = false;
            for (Inline? part = inline; part is not null; part = part.Parent as Inline)
            {
                underline |= part.TextDecorations.Any(d => d.Location == TextDecorationLocation.Underline);
                strikethrough |= part.TextDecorations.Any(d => d.Location == TextDecorationLocation.Strikethrough);
            }
            return new AttributedTextRun(text, inline.FontFamily.Source, inline.FontSize,
                inline.FontWeight.ToOpenTypeWeight() >= 600, inline.FontStyle != FontStyles.Normal,
                underline, strikethrough, (inline.Foreground as SolidColorBrush)?.Color);
        }

        void ReadInlines(InlineCollection inlines)
        {
            foreach (var inline in inlines)
            {
                switch (inline)
                {
                    case Run run:
                        Add(ReadRun(run, run.Text));
                        break;
                    case LineBreak lineBreak:
                        Add(ReadRun(lineBreak, "\n"));
                        break;
                    case Span span:
                        ReadInlines(span.Inlines);
                        break;
                }
            }
        }

        IEnumerable<Paragraph> Paragraphs(BlockCollection blocks)
        {
            foreach (var block in blocks)
            {
                switch (block)
                {
                    case Paragraph paragraph:
                        yield return paragraph;
                        break;
                    case Section section:
                        foreach (var child in Paragraphs(section.Blocks))
                            yield return child;
                        break;
                    case System.Windows.Documents.List list:
                        foreach (var item in list.ListItems)
                            foreach (var child in Paragraphs(item.Blocks))
                                yield return child;
                        break;
                    case Table table:
                        foreach (var group in table.RowGroups)
                            foreach (var row in group.Rows)
                                foreach (var cell in row.Cells)
                                    foreach (var child in Paragraphs(cell.Blocks))
                                        yield return child;
                        break;
                }
            }
        }

        bool first = true;
        var alignment = document.TextAlignment;
        foreach (var paragraph in Paragraphs(document.Blocks))
        {
            if (first)
                alignment = paragraph.TextAlignment;
            else
            {
                var line = runs.Count > 0 ? runs[^1] with { Text = "\n" } : new AttributedTextRun("\n");
                Add(line);
            }
            first = false;
            ReadInlines(paragraph.Inlines);
        }
        return new AttributedText(runs, alignment);
    }

    private sealed record ModelRtfRuns(TextAlignment Alignment, ModelRtfRun[] Runs);
    private sealed record ModelRtfRun(string? Text, string? FontFamily, double? FontSize, bool Bold, bool Italic,
        bool Underline, bool Strikethrough, string? Foreground);
}
