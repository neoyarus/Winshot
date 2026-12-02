using System.Windows.Documents;

namespace Winshot;

public sealed record AttributedTextRun(string Text, string? FontFamily = null, double? FontSize = null,
    bool Bold = false, bool Italic = false, bool Underline = false, bool Strikethrough = false, Color? Foreground = null);

public sealed class AttributedText(IEnumerable<AttributedTextRun> runs, TextAlignment alignment = TextAlignment.Left)
{
    public List<AttributedTextRun> Runs { get; } = runs.ToList();
    public TextAlignment Alignment { get; set; } = alignment;
    public string Text => string.Concat(Runs.Select(run => run.Text));

    public AttributedText Clone() => new(Runs, Alignment);

    // Keep the existing attributedTextRTF payload editable using standard RTF.
    public byte[] ToRtf()
    {
        var document = ToDocument();
        using var stream = new MemoryStream();
        new TextRange(document.ContentStart, document.ContentEnd).Save(stream, DataFormats.Rtf);
        return stream.ToArray();
    }

    public static AttributedText? FromRtf(byte[] rtf)
    {
        if (rtf.Length > SavedCaptureValidation.MaximumRTFBytes || !rtf.AsSpan().StartsWith(@"{\rtf"u8))
            return null;
        try
        {
            var document = NewDocument();
            using var stream = new MemoryStream(rtf, writable: false);
            new TextRange(document.ContentStart, document.ContentEnd).Load(stream, DataFormats.Rtf);
            return FromDocument(document);
        }
        catch (Exception e) when (e is ArgumentException or IOException or InvalidOperationException or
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
            var run = new Run(item.Text)
            {
                FontFamily = OutlineTextRenderer.Font(item.FontFamily),
                FontSize = SavedCaptureValidation.Bounded(item.FontSize ?? 20, 1, 4096, 20),
                FontWeight = item.Bold ? FontWeights.Bold : FontWeights.Normal,
                FontStyle = item.Italic ? FontStyles.Italic : FontStyles.Normal,
                TextDecorations = OutlineTextRenderer.Decorations(item.Underline, item.Strikethrough),
                Foreground = (item.Foreground ?? Colors.Black).ToBrush()
            };
            paragraph.Inlines.Add(run);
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

        static AttributedTextRun ReadRun(Inline inline, string text) => new(text, inline.FontFamily.Source,
            inline.FontSize, inline.FontWeight.ToOpenTypeWeight() >= 600, inline.FontStyle != FontStyles.Normal,
            inline.TextDecorations.Any(d => d.Location == TextDecorationLocation.Underline),
            inline.TextDecorations.Any(d => d.Location == TextDecorationLocation.Strikethrough),
            (inline.Foreground as SolidColorBrush)?.Color);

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
}
